/* CAN (SocketCAN, socketcand or Vector's virtual channels) plus XCP on Ethernet (TCP and UDP) for the demo's XCP core. */
#ifndef DEMO_TRANSPORT_H
#define DEMO_TRANSPORT_H

#include <stdint.h>

#define DEMO_XCP_PORT 5555  /* default XCP on Ethernet port */

/* Open CAN on ifname (a SocketCAN interface on Linux; elsewhere, or with
 * "@host:port" after the name, a socketcand server; vector1 and vector2 on
 * Windows, a virtual channel of the Vector driver) and TCP/UDP on 0.0.0.0:port, then xcp_init().
 * 0 on success, -1 if CAN failed, -2 if Ethernet failed. */
int demo_transport_init(const char *ifname, uint32_t cmd_id, uint32_t res_id, uint16_t port);
/* What went wrong, after an init or a poll that failed. */
const char *demo_transport_error(void);
/* Wait up to timeout_ms on every socket and handle what arrived. <0 when the
 * CAN interface is lost. */
int demo_transport_poll(int timeout_ms);

#endif
