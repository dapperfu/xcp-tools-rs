/* xcp_vector.c - XCP on CAN on a virtual channel of the Vector driver
 * (Windows), through Vector's XL Driver Library: the way to CANape on the
 * same PC. One XCP packet per classic CAN frame.
 *
 * vxlapi64.dll is loaded when a channel is opened, so a program needs it
 * neither to build nor to start. The declarations below are those of the
 * library's documented C interface that are used here.
 */
#include "xcp.h"
#include "xcp_vector.h"

#ifdef XCP_VECTOR

#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define VXL_QUEUE_IS_EMPTY 10
#define VXL_HWTYPE_VIRTUAL 1
#define VXL_BUS_TYPE_CAN 1u
#define VXL_INTERFACE_VERSION 3u    /* classic CAN events */
#define VXL_RX_QUEUE 4096u          /* events; a power of two */
#define VXL_RECEIVE_MSG 1
#define VXL_TRANSMIT_MSG 10
/* Error frame, remote frame, and the receipts of sent frames. */
#define VXL_NOT_DATA (0x0001 | 0x0010 | 0x0040 | 0x0080)
#define VXL_EXTENDED 0x80000000u

#ifdef _WIN64
#define VXL_DLL "vxlapi64.dll"
#else
#define VXL_DLL "vxlapi.dll"
#endif

/* XLevent with the CAN message of its union. */
typedef struct {
    uint8_t tag, channel;
    uint16_t trans_id, port;
    uint8_t flags, reserved;
    uint64_t time_stamp;
    uint32_t id;
    uint16_t msg_flags, dlc;
    uint64_t res1;
    uint8_t data[8];
    uint64_t res2;
} vxl_event_t;
typedef char vxl_event_is_48_bytes[sizeof(vxl_event_t) == 48 ? 1 : -1];

static struct {
    short (WINAPI *open_driver)(void);
    uint64_t (WINAPI *channel_mask)(int, int, int);
    short (WINAPI *open_port)(long *, const char *, uint64_t, uint64_t *,
                              unsigned, unsigned, unsigned);
    short (WINAPI *set_notification)(long, void **, int);
    short (WINAPI *activate)(long, uint64_t, unsigned, unsigned);
    short (WINAPI *deactivate)(long, uint64_t);
    short (WINAPI *close_port)(long);
    short (WINAPI *receive)(long, unsigned *, vxl_event_t *);
    short (WINAPI *transmit)(long, uint64_t, unsigned *, vxl_event_t *);
    const char *(WINAPI *error_string)(short);
} vxl;

static char error_text[256];

const char *xcp_vxl_error(void)
{
    return error_text;
}

static int check(short status, const char *call)
{
    if (status == 0)
        return 0;
    snprintf(error_text, sizeof error_text, "Vector driver: %s: %s (%d)",
             call, vxl.error_string(status), status);
    return -1;
}

static HMODULE load_library(void)
{
    char path[MAX_PATH + 32];
    DWORD size = MAX_PATH;
    size_t n;
    HMODULE dll = LoadLibraryExA(VXL_DLL, NULL,
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (dll)
        return dll;
    if (RegGetValueA(HKEY_LOCAL_MACHINE, "SOFTWARE\\VECTOR\\CANape", "Path",
                     RRF_RT_REG_SZ, NULL, path, &size) != ERROR_SUCCESS)
        return NULL;
    n = strlen(path);
    while (n && path[n - 1] == '\\')
        n--;
    snprintf(path + n, sizeof path - n, "\\Exec64\\%s", VXL_DLL);
    return LoadLibraryExA(path, NULL,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
}

/* Load the library and open its driver, once for the life of the program. */
static int start_driver(void)
{
    static int started;
    HMODULE dll;
    if (started)
        return 0;
    dll = load_library();
    if (!dll) {
        snprintf(error_text, sizeof error_text, "Vector driver: %s not found; it comes "
                 "with CANape, or put it beside this program", VXL_DLL);
        return -1;
    }
#define VXL_FUNCTION(field, name) do { \
        void (*f)(void) = (void (*)(void))GetProcAddress(dll, name); \
        if (!f) { \
            snprintf(error_text, sizeof error_text, "Vector driver: %s has no %s", \
                     VXL_DLL, name); \
            FreeLibrary(dll); \
            return -1; \
        } \
        memcpy(&vxl.field, &f, sizeof f); \
    } while (0)
    VXL_FUNCTION(open_driver, "xlOpenDriver");
    VXL_FUNCTION(channel_mask, "xlGetChannelMask");
    VXL_FUNCTION(open_port, "xlOpenPort");
    VXL_FUNCTION(set_notification, "xlSetNotification");
    VXL_FUNCTION(activate, "xlActivateChannel");
    VXL_FUNCTION(deactivate, "xlDeactivateChannel");
    VXL_FUNCTION(close_port, "xlClosePort");
    VXL_FUNCTION(receive, "xlReceive");
    VXL_FUNCTION(transmit, "xlCanTransmit");
    VXL_FUNCTION(error_string, "xlGetErrorString");
#undef VXL_FUNCTION
    if (check(vxl.open_driver(), "xlOpenDriver") < 0)
        return -1;
    started = 1;
    return 0;
}

int xcp_vxl_channel(const char *ifname)
{
    char *end;
    unsigned long n;
    if (!ifname || _strnicmp(ifname, "vector", 6) != 0 ||
        ifname[6] < '0' || ifname[6] > '9')
        return 0;
    n = strtoul(ifname + 6, &end, 10);
    return *end || n > 255 ? 0 : (int)n;
}

int xcp_vxl_open(xcp_vxl_t *c, const char *ifname)
{
    int channel = xcp_vxl_channel(ifname);
    uint64_t permission = 0;    /* no init access: CANape can then have it */

    c->port = XCP_VXL_CLOSED;
    if (start_driver() < 0)
        return -1;
    c->mask = channel ? vxl.channel_mask(VXL_HWTYPE_VIRTUAL, 0, channel - 1) : 0;
    if (!c->mask) {
        snprintf(error_text, sizeof error_text,
                 "Vector driver: no virtual CAN channel %d", channel);
        return -1;
    }
    if (check(vxl.open_port(&c->port, "xcp-server", c->mask, &permission, VXL_RX_QUEUE,
                            VXL_INTERFACE_VERSION, VXL_BUS_TYPE_CAN), "xlOpenPort") < 0) {
        c->port = XCP_VXL_CLOSED;
        return -1;
    }
    if (check(vxl.set_notification(c->port, &c->received, 1), "xlSetNotification") < 0 ||
        check(vxl.activate(c->port, c->mask, VXL_BUS_TYPE_CAN, 0), "xlActivateChannel") < 0) {
        xcp_vxl_close(c);
        return -1;
    }
    return 0;
}

int xcp_vxl_send(xcp_vxl_t *c, uint32_t id, const uint8_t *data, uint16_t len)
{
    vxl_event_t event;
    unsigned count = 1;
    if (c->port == XCP_VXL_CLOSED)
        return -1;
    if (len > 8)
        len = 8;
    memset(&event, 0, sizeof event);
    event.tag = VXL_TRANSMIT_MSG;
    event.id = id > 0x7FF ? id | VXL_EXTENDED : id;
    event.dlc = len;
    memcpy(event.data, data, len);
    return check(vxl.transmit(c->port, c->mask, &count, &event), "xlCanTransmit");
}

int xcp_vxl_frame(xcp_vxl_t *c, uint32_t id, uint8_t data[8])
{
    uint32_t want = id > 0x7FF ? id | VXL_EXTENDED : id;
    if (c->port == XCP_VXL_CLOSED)
        return -1;
    for (;;) {
        vxl_event_t event;
        unsigned count = 1;
        short status = vxl.receive(c->port, &count, &event);
        if (status == VXL_QUEUE_IS_EMPTY)
            return 0;
        if (check(status, "xlReceive") < 0)
            return -1;
        if (count && event.tag == VXL_RECEIVE_MSG && !(event.msg_flags & VXL_NOT_DATA) &&
            event.id == want && event.dlc) {
            int len = event.dlc > 8 ? 8 : event.dlc;
            memcpy(data, event.data, (size_t)len);
            return len;
        }
    }
}

void xcp_vxl_wait(xcp_vxl_t *c, int timeout_ms)
{
    if (c->port != XCP_VXL_CLOSED && timeout_ms > 0)
        WaitForSingleObject(c->received, (DWORD)timeout_ms);
}

void xcp_vxl_close(xcp_vxl_t *c)
{
    if (c->port != XCP_VXL_CLOSED) {
        vxl.deactivate(c->port, c->mask);
        vxl.close_port(c->port);
    }
    c->port = XCP_VXL_CLOSED;
}

/* ---- transport --------------------------------------------------------- */

static xcp_vxl_t bus = { XCP_VXL_CLOSED, 0, 0 };
static uint32_t bus_cmd_id, bus_res_id;

static int bus_send(void *ctx, uint8_t *pkt, uint16_t len)
{
    (void)ctx;
    return xcp_vxl_send(&bus, bus_res_id, pkt, len);
}

int xcp_vector_init(const char *ifname, uint32_t cmd_id, uint32_t res_id)
{
    xcp_vector_close();
    if (xcp_vxl_open(&bus, ifname) < 0)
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
    while ((n = xcp_vxl_frame(&bus, bus_cmd_id, data)) > 0) {
        xcp_command(data, (uint16_t)n);
        count++;
    }
    return n < 0 ? -1 : count;
}

int xcp_vector_poll(int timeout_ms)
{
    int n = run_commands();
    if (n == 0 && timeout_ms > 0) {
        xcp_vxl_wait(&bus, timeout_ms);
        n = run_commands();
    }
    return n < 0 ? -1 : 0;
}

void xcp_vector_close(void)
{
    xcp_vxl_close(&bus);
}

#else

int xcp_vector_init(const char *ifname, uint32_t cmd_id, uint32_t res_id)
{
    (void)ifname;
    (void)cmd_id;
    (void)res_id;
    return -1;
}
int xcp_vector_poll(int timeout_ms)
{
    (void)timeout_ms;
    return -1;
}
void xcp_vector_close(void) {}

#endif
