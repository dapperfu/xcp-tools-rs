/* CAN demo. Build with XCP_MAX_CTO=8 and XCP_MAX_DTO=8.
 *   sudo ip link add dev vcan0 type vcan && sudo ip link set up vcan0
 *   ./xcp_demo_can vcan0
 * On Windows, or for vcan0@host:port, it uses a socketcand server such as
 * vcan-gateway of vcan-rs. vector1 and vector2 are, on Windows, the virtual
 * CAN channels of the Vector driver, for CANape on the same PC.
 * Master uses command id 0x7E0 and response id 0x7E1.
 */
#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "xcp.h"
#include "xcp_socketcand.h"
#include "xcp_vector.h"
#ifdef _WIN32
#include <windows.h>
#include <timeapi.h>
#endif

volatile uint32_t XCP_MEAS(demo_counter, "10ms");
volatile uint8_t XCP_CAL(demo_enable);

static const xcp_event_desc_t events[] = {
    { "10ms", 10, 6 },
};

uint32_t xcp_port_timestamp(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint32_t)((uint64_t)ts.tv_sec * 1000000u + (uint64_t)ts.tv_nsec / 1000u);
}

static int64_t now_us(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000 + ts.tv_nsec / 1000;
}

int main(int argc, char **argv)
{
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "-h") == 0 || strcmp(argv[i], "--help") == 0) {
            printf("Usage: %s [ifname]\n\nArguments:\n  ifname       CAN interface, vcan0@host:port for a socketcand server, or\n               vector1 and vector2 for the virtual CAN channels of Vector's\n               driver (Windows; for CANape) (default: vcan0)\n\nOptions:\n  -h, --help   show this help\n", argv[0]);
            return 0;
        }
    }
    const char *ifname = argc > 1 ? argv[1] : "vcan0";
    int (*poll_can)(int) = NULL;
    int64_t next;

#ifdef _WIN32
    timeBeginPeriod(1);  /* waits are rounded up to 15.6 ms otherwise */
#endif
    demo_enable = 1;
#ifdef __linux__
    if (!strchr(ifname, '@')) {
        if (xcp_socketcan_init(ifname, 0x7E0, 0x7E1) != 0) {
            perror("xcp_socketcan_init");
            return 1;
        }
        poll_can = xcp_socketcan_poll;
    }
#endif
#ifdef XCP_VECTOR
    if (xcp_vxl_channel(ifname) > 0) {
        if (xcp_vector_init(ifname, 0x7E0, 0x7E1) != 0) {
            fprintf(stderr, "%s\n", xcp_vxl_error());
            return 1;
        }
        poll_can = xcp_vector_poll;
    }
#endif
    if (!poll_can) {
        if (xcp_socketcand_init(ifname, 0x7E0, 0x7E1) != 0) {
            fprintf(stderr, "%s\n", xcp_scd_error());
            return 1;
        }
        poll_can = xcp_socketcand_poll;
    }
    xcp_set_events(events, 1);
    printf("xcp_demo_can on %s  cmd 0x7E0  res 0x7E1  counter @ %p\n",
           ifname, (void *)&demo_counter);
    fflush(stdout);
    next = now_us() + 10000;
    for (;;) {
        int64_t wait = next - now_us();
        if (wait > 0) {
            if (poll_can((int)((wait + 999) / 1000)) < 0) {
                fprintf(stderr, "CAN interface lost\n");
                return 1;
            }
            continue;
        }
        next += 10000;
        if (demo_enable)
            demo_counter++;
        XCP_EVENT("10ms");
        poll_can(0);
    }
}
