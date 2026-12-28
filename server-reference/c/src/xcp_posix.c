/* xcp_posix.c - XCP on Ethernet (TCP + UDP on the same port) for hosts:
 * Unix and Windows. */
#if (defined(__unix__) || defined(__APPLE__) || defined(_WIN32)) && !defined(ARDUINO)

#ifndef _POSIX_C_SOURCE
#  define _POSIX_C_SOURCE 200809L
#endif
#include <string.h>
#include <time.h>

#include "xcp.h"
#include "xcp_host_socket.h"

enum { LINK_NONE, LINK_UDP, LINK_TCP };

static xcp_sock_t udp_fd = XCP_NO_SOCK, lst_fd = XCP_NO_SOCK, tcp_fd = XCP_NO_SOCK;
static int active = LINK_NONE;
static struct sockaddr_in udp_peer;
static uint16_t tx_ctr;
static xcp_deframer_t tcp_rx;

uint32_t xcp_port_timestamp(void)
{
#ifdef _WIN32
    LARGE_INTEGER now, rate;
    QueryPerformanceFrequency(&rate);
    QueryPerformanceCounter(&now);
    return (uint32_t)((uint64_t)(now.QuadPart / rate.QuadPart) * 1000000u +
                      (uint64_t)(now.QuadPart % rate.QuadPart) * 1000000u / (uint64_t)rate.QuadPart);
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint32_t)((uint64_t)ts.tv_sec * 1000000u + (uint64_t)ts.tv_nsec / 1000u);
#endif
}

static int posix_send(void *ctx, uint8_t *pkt, uint16_t len)
{
    uint8_t *f = xcp_frame(pkt, len, &tx_ctr);
    int n = len + XCP_TL_HEADROOM;
    (void)ctx;
    if (active == LINK_UDP) {
        return sendto(udp_fd, (const char *)f, (xcp_sock_len_t)n, 0,
                      (struct sockaddr *)&udp_peer, sizeof udp_peer) < 0 ? -1 : 0;
    }
    if (active == LINK_TCP && tcp_fd != XCP_NO_SOCK) {
        while (n) {
            int w = (int)send(tcp_fd, (const char *)f, (xcp_sock_len_t)n, MSG_NOSIGNAL);
            if (w < 0) {
                if (xcp_sock_interrupted())
                    continue;
                if (xcp_sock_again()) {
                    struct pollfd p = { tcp_fd, POLLOUT, 0 };
                    if (xcp_sock_poll(&p, 1, 100) <= 0)
                        return -1;      /* master not reading: drop */
                    continue;
                }
                return -1;
            }
            f += w;
            n -= w;
        }
        return 0;
    }
    return -1;
}

static void tcp_drop(void)
{
    if (tcp_fd != XCP_NO_SOCK)
        xcp_sock_close(tcp_fd);
    tcp_fd = XCP_NO_SOCK;
    if (active == LINK_TCP) {
        active = LINK_NONE;
        xcp_disconnect();
    }
}

void xcp_posix_close(void)
{
    tcp_drop();
    if (udp_fd != XCP_NO_SOCK) xcp_sock_close(udp_fd);
    if (lst_fd != XCP_NO_SOCK) xcp_sock_close(lst_fd);
    udp_fd = lst_fd = XCP_NO_SOCK;
    active = LINK_NONE;
}

int xcp_posix_init(uint16_t port)
{
    struct sockaddr_in a;

    if (xcp_sock_start() != 0)
        return -1;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_ANY);
    a.sin_port = htons(port);

    udp_fd = socket(AF_INET, SOCK_DGRAM, 0);
    lst_fd = socket(AF_INET, SOCK_STREAM, 0);
    if (udp_fd == XCP_NO_SOCK || lst_fd == XCP_NO_SOCK)
        goto fail;
#ifndef _WIN32  /* there it would let two programs share the port */
    {
        int one = 1;
        setsockopt(udp_fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
        setsockopt(lst_fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
    }
#endif
    if (bind(udp_fd, (struct sockaddr *)&a, sizeof a) < 0)
        goto fail;
    if (bind(lst_fd, (struct sockaddr *)&a, sizeof a) < 0 || listen(lst_fd, 1) < 0)
        goto fail;

    xcp_deframer_reset(&tcp_rx);
    tx_ctr = 0;
    active = LINK_NONE;
    xcp_init(posix_send, 0);
    return 0;
fail:
    xcp_posix_close();
    return -1;
}

int xcp_posix_poll(int timeout_ms)
{
    struct pollfd p[3];
    int n = 2, rc;

    p[0].fd = udp_fd; p[0].events = POLLIN; p[0].revents = 0;
    p[1].fd = lst_fd; p[1].events = POLLIN; p[1].revents = 0;
    if (tcp_fd != XCP_NO_SOCK) {
        p[2].fd = tcp_fd; p[2].events = POLLIN; p[2].revents = 0;
        n = 3;
    }
    rc = xcp_sock_poll(p, n, timeout_ms);
    if (rc < 0)
        return xcp_sock_interrupted() ? 0 : -1;
    if (rc == 0)
        return 0;

    if (p[0].revents & POLLIN) {
        uint8_t buf[XCP_MAX_CTO + XCP_TL_HEADROOM + 64];
        struct sockaddr_in from;
        socklen_t fl = sizeof from;
        int r = (int)recvfrom(udp_fd, (char *)buf, sizeof buf, 0, (struct sockaddr *)&from, &fl);
        int off = 0;
        /* A datagram carries one or more complete frames. */
        while (r - off >= XCP_TL_HEADROOM) {
            uint16_t len = (uint16_t)(buf[off] | (buf[off + 1] << 8));
            if (len == 0 || len > XCP_MAX_CTO || off + XCP_TL_HEADROOM + len > r)
                break;
            if (active == LINK_TCP && buf[off + XCP_TL_HEADROOM] != 0xFF)
                break;                  /* TCP session owns the slave */
            if (active != LINK_UDP || memcmp(&from, &udp_peer, sizeof from) != 0) {
                /* Only CONNECT may move the session to a new UDP peer. */
                if (xcp_is_connected() && buf[off + XCP_TL_HEADROOM] != 0xFF)
                    break;
                udp_peer = from;
                active = LINK_UDP;
            }
            xcp_command(buf + off + XCP_TL_HEADROOM, len);
            off += XCP_TL_HEADROOM + len;
        }
    }

    if (p[1].revents & POLLIN) {
        xcp_sock_t fd = accept(lst_fd, 0, 0);
        if (fd != XCP_NO_SOCK) {
            int one = 1;
            tcp_drop();                 /* newest master wins */
            tcp_fd = fd;
            xcp_sock_nonblock(fd);
            setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, (const char *)&one, sizeof one);
            xcp_deframer_reset(&tcp_rx);
        }
    }

    if (n == 3 && (p[2].revents & (POLLIN | POLLHUP | POLLERR))) {
        uint8_t buf[512];
        int r = (int)recv(tcp_fd, (char *)buf, sizeof buf, 0);
        if (r > 0) {
            if (active != LINK_TCP) {
                if (active == LINK_UDP)
                    xcp_disconnect();
                active = LINK_TCP;
            }
            xcp_deframer_feed(&tcp_rx, buf, (size_t)r);
        } else if (r == 0 || (!xcp_sock_again() && !xcp_sock_interrupted())) {
            tcp_drop();
        }
    }
    return 0;
}

#else
typedef int xcp_posix_unused_t; /* keep ISO C happy on other targets */
#endif
