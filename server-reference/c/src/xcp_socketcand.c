/* xcp_socketcand.c - XCP on CAN through a socketcand server, for a PC
 * without SocketCAN: on Windows, vcan-gateway of the vcan-rs project.
 *
 * socketcand carries CAN over TCP as text. The server greets with "< hi >";
 * the client sends "< open BUS >" and "< rawmode >", each answered with
 * "< ok >". Then "< send ID LEN B0 B1 .. >" transmits a frame and
 * "< frame ID SECONDS.MICROS B0B1.. >" is a received one. Identifiers are
 * hexadecimal, with 8 digits when they are extended.
 */
#if !defined(_WIN32) && !defined(_DEFAULT_SOURCE)
#  define _DEFAULT_SOURCE
#endif
#include "xcp.h"
#include "xcp_socketcand.h"

#ifdef XCP_HOST_SOCKETS

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SCD_HOST "127.0.0.1"
#define SCD_PORT "29537"        /* vcan-gateway; the Linux daemon has 29536 */
#define SCD_TIMEOUT_MS 2000     /* for each answer while opening */
#define SCD_SEND_MS 500         /* for a server that does not read */

static char error_text[256];

const char *xcp_scd_error(void)
{
    return error_text;
}

void xcp_scd_close(xcp_scd_t *c)
{
    if (c->fd != XCP_NO_SOCK)
        xcp_sock_close(c->fd);
    c->fd = XCP_NO_SOCK;
    c->len = 0;
}

static int lost(xcp_scd_t *c, const char *why)
{
    snprintf(error_text, sizeof error_text, "socketcand: %s", why);
    xcp_scd_close(c);
    return -1;
}

static int send_text(xcp_scd_t *c, const char *text)
{
    size_t left = strlen(text);
    if (c->fd == XCP_NO_SOCK)
        return -1;
    while (left) {
        int n = (int)send(c->fd, text, (int)left, MSG_NOSIGNAL);
        if (n >= 0) {
            text += n;
            left -= (size_t)n;
        } else if (xcp_sock_again()) {
            struct pollfd p;
            p.fd = c->fd;
            p.events = POLLOUT;
            p.revents = 0;
            /* Half a command cannot be taken back, so give up. */
            if (xcp_sock_poll(&p, 1, SCD_SEND_MS) <= 0)
                return lost(c, "the server does not read");
        } else if (!xcp_sock_interrupted()) {
            return lost(c, "the connection was lost");
        }
    }
    return 0;
}

int xcp_scd_send(xcp_scd_t *c, uint32_t id, const uint8_t *data, uint16_t len)
{
    char text[64];
    int n;
    if (len > 8)
        len = 8;
    n = snprintf(text, sizeof text, id > 0x7FF ? "< send %08lX %u " : "< send %03lX %u ",
                 (unsigned long)id, (unsigned)len);
    for (uint16_t i = 0; i < len; i++)
        n += snprintf(text + n, sizeof text - (size_t)n, "%02X ", (unsigned)data[i]);
    snprintf(text + n, sizeof text - (size_t)n, ">");
    return send_text(c, text);
}

int xcp_scd_fill(xcp_scd_t *c)
{
    int n;
    if (c->fd == XCP_NO_SOCK)
        return -1;
    /* xcp_scd_frame() leaves less than one element, unless it is no
     * socketcand server. */
    if (c->len >= sizeof c->buf)
        return lost(c, "the server does not speak socketcand");
    n = (int)recv(c->fd, c->buf + c->len, (int)(sizeof c->buf - c->len), 0);
    if (n > 0) {
        c->len += (size_t)n;
        return 0;
    }
    if (n < 0 && (xcp_sock_again() || xcp_sock_interrupted()))
        return 0;
    return lost(c, "the server closed the connection");
}

/* Move the text of the next "< .. >" to out. 0 if there is none yet. */
static int next_element(xcp_scd_t *c, char *out, size_t size)
{
    char *end = memchr(c->buf, '>', c->len);
    size_t used, from = 0, n;
    if (!end)
        return 0;
    used = (size_t)(end - c->buf) + 1;
    while (from + 1 < used && c->buf[from] != '<')
        from++;
    from++;
    while (from + 1 < used && c->buf[from] == ' ')
        from++;
    n = from < used ? used - 1 - from : 0;
    while (n && c->buf[from + n - 1] == ' ')
        n--;
    if (n >= size)
        n = size - 1;
    memcpy(out, c->buf + from, n);
    out[n] = '\0';
    c->len -= used;
    memmove(c->buf, c->buf + used, c->len);
    return 1;
}

static int hex_digit(char ch)
{
    if (ch >= '0' && ch <= '9')
        return ch - '0';
    if (ch >= 'a' && ch <= 'f')
        return ch - 'a' + 10;
    if (ch >= 'A' && ch <= 'F')
        return ch - 'A' + 10;
    return -1;
}

/* "frame ID SECONDS.MICROS DATA"; the data bytes may be separated. */
static int parse_frame(const char *s, uint32_t id, uint8_t data[8])
{
    char *end;
    int n = 0;
    if (strncmp(s, "frame ", 6) != 0)
        return 0;
    s += 6;
    if (strtoul(s, &end, 16) != id || *end != ' ' || (end - s == 8) != (id > 0x7FF))
        return 0;
    s = strchr(end + 1, ' ');
    if (!s)
        return 0;
    for (;;) {
        int high, low;
        while (*s == ' ')
            s++;
        if (!*s)
            return n;
        high = hex_digit(s[0]);
        low = high < 0 ? -1 : hex_digit(s[1]);
        if (low < 0 || n == 8)
            return 0;
        data[n++] = (uint8_t)(high << 4 | low);
        s += 2;
    }
}

int xcp_scd_frame(xcp_scd_t *c, uint32_t id, uint8_t data[8])
{
    char text[128];
    while (next_element(c, text, sizeof text)) {
        int n = parse_frame(text, id, data);
        if (n > 0)
            return n;
    }
    return 0;
}

/* Wait for the answer to an opening command. */
static int expect(xcp_scd_t *c, const char *answer)
{
    char text[128];
    while (!next_element(c, text, sizeof text)) {
        struct pollfd p;
        p.fd = c->fd;
        p.events = POLLIN;
        p.revents = 0;
        if (xcp_sock_poll(&p, 1, SCD_TIMEOUT_MS) <= 0)
            return lost(c, "the server does not answer");
        if (xcp_scd_fill(c) < 0)
            return -1;
    }
    if (strcmp(text, answer) != 0) {
        char why[160];
        snprintf(why, sizeof why, "the server answered \"%s\"", text);
        return lost(c, why);
    }
    return 0;
}

/* Split `ifname` into the bus, the host and the port. */
static int parse_interface(const char *s, char *bus, size_t bus_size,
                           char *host, size_t host_size, const char **port)
{
    const char *at = strchr(s, '@');
    const char *url;
    size_t n = at ? (size_t)(at - s) : strlen(s);
    char *colon;

    *port = SCD_PORT;
    if (n == 0 || n >= bus_size)
        return -1;
    memcpy(bus, s, n);
    bus[n] = '\0';
    if (strpbrk(bus, " <>\t\r\n"))
        return -1;
    if (!at) {
        snprintf(host, host_size, "%s", SCD_HOST);
        return 0;
    }
    url = strstr(at + 1, "can://");
    s = url ? url + 6 : at + 1;
    n = strcspn(s, url ? ")/ " : " ");
    if (n == 0 || n >= host_size)
        return -1;
    memcpy(host, s, n);
    host[n] = '\0';
    if (host[0] == '[') {               /* [::1]:29537 */
        char *close = strchr(host, ']');
        if (!close)
            return -1;
        *close = '\0';
        if (close[1] == ':')
            *port = close + 2;
        memmove(host, host + 1, strlen(host));
        return 0;
    }
    colon = strrchr(host, ':');
    if (colon) {
        *colon = '\0';
        *port = colon + 1;
    }
    return 0;
}

int xcp_scd_open(xcp_scd_t *c, const char *ifname)
{
    char bus[32], host[128], text[64];
    const char *port;
    struct addrinfo hints, *list, *a;
    int one = 1;

    c->fd = XCP_NO_SOCK;
    c->len = 0;
    if (!ifname || parse_interface(ifname, bus, sizeof bus, host, sizeof host, &port) < 0) {
        snprintf(error_text, sizeof error_text, "socketcand: invalid CAN interface");
        return -1;
    }
    memset(&hints, 0, sizeof hints);
    hints.ai_socktype = SOCK_STREAM;
    if (xcp_sock_start() < 0 || getaddrinfo(host, port, &hints, &list) != 0) {
        snprintf(error_text, sizeof error_text, "socketcand: unknown host %s:%s", host, port);
        return -1;
    }
    for (a = list; a; a = a->ai_next) {
        c->fd = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
        if (c->fd == XCP_NO_SOCK)
            continue;
        if (connect(c->fd, a->ai_addr, (socklen_t)a->ai_addrlen) == 0)
            break;
        xcp_scd_close(c);
    }
    freeaddrinfo(list);
    if (c->fd == XCP_NO_SOCK) {
        snprintf(error_text, sizeof error_text,
                 "socketcand: no server at %s:%s (is vcan-gateway running?)", host, port);
        return -1;
    }
    setsockopt(c->fd, IPPROTO_TCP, TCP_NODELAY, (const char *)&one, sizeof one);
    xcp_sock_nonblock(c->fd);

    snprintf(text, sizeof text, "< open %s >", bus);
    if (expect(c, "hi") < 0 || send_text(c, text) < 0 || expect(c, "ok") < 0 ||
        send_text(c, "< rawmode >") < 0 || expect(c, "ok") < 0)
        return -1;
    return 0;
}

/* ---- transport --------------------------------------------------------- */

static xcp_scd_t bus = { XCP_NO_SOCK, 0, { 0 } };
static uint32_t bus_cmd_id, bus_res_id;

static int bus_send(void *ctx, uint8_t *pkt, uint16_t len)
{
    (void)ctx;
    return xcp_scd_send(&bus, bus_res_id, pkt, len);
}

int xcp_socketcand_init(const char *ifname, uint32_t cmd_id, uint32_t res_id)
{
    xcp_socketcand_close();
    if (xcp_scd_open(&bus, ifname) < 0)
        return -1;
    bus_cmd_id = cmd_id;
    bus_res_id = res_id;
    xcp_init(bus_send, 0);
    return 0;
}

static int run_commands(void)
{
    uint8_t data[8];
    int n, count = 0;
    while ((n = xcp_scd_frame(&bus, bus_cmd_id, data)) > 0) {
        xcp_command(data, (uint16_t)n);
        count++;
    }
    return count;
}

int xcp_socketcand_poll(int timeout_ms)
{
    struct pollfd p;
    if (bus.fd == XCP_NO_SOCK)
        return -1;
    if (run_commands())                 /* came with the opening answers */
        return 0;
    p.fd = bus.fd;
    p.events = POLLIN;
    p.revents = 0;
    if (xcp_sock_poll(&p, 1, timeout_ms) <= 0)
        return 0;
    if (xcp_scd_fill(&bus) < 0)
        return -1;
    run_commands();
    return 0;
}

void xcp_socketcand_close(void)
{
    xcp_scd_close(&bus);
}

#else

int xcp_socketcand_init(const char *ifname, uint32_t cmd_id, uint32_t res_id)
{
    (void)ifname;
    (void)cmd_id;
    (void)res_id;
    return -1;
}
int xcp_socketcand_poll(int timeout_ms)
{
    (void)timeout_ms;
    return -1;
}
void xcp_socketcand_close(void) {}

#endif
