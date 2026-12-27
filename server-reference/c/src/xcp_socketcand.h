/* xcp_socketcand.h - a CAN bus of a socketcand server, for a program that
 * polls its own sockets. xcp_socketcand_init() in xcp.h is the ready-made
 * transport. */
#ifndef XCP_SOCKETCAND_H
#define XCP_SOCKETCAND_H

#include <stddef.h>
#include <stdint.h>
#include "xcp_host_socket.h"

#ifdef XCP_HOST_SOCKETS

typedef struct {
    xcp_sock_t fd;      /* for poll(); XCP_NO_SOCK when closed */
    size_t len;         /* bytes in buf */
    char buf[1024];     /* received text not handled yet */
} xcp_scd_t;

/* Connect and open the bus. `ifname` is
 *   vcan0                                 vcan-rs on this computer
 *   vcan0@host[:port]                     another server
 *   vcan0@vcan-rs (can://127.0.0.1:29537) the text vcan-rs copies
 * 0 on success; otherwise xcp_scd_error() says why. */
int xcp_scd_open(xcp_scd_t *c, const char *ifname);
/* Send up to 8 bytes. An id above 0x7FF is sent as an extended one. A
 * failure closes the connection. */
int xcp_scd_send(xcp_scd_t *c, uint32_t id, const uint8_t *data, uint16_t len);
/* Read what has arrived; call when fd is readable. <0 if the connection is
 * lost. Then take the frames with xcp_scd_frame(). */
int xcp_scd_fill(xcp_scd_t *c);
/* Next received frame with this id: its length, 0 if there is none. */
int xcp_scd_frame(xcp_scd_t *c, uint32_t id, uint8_t data[8]);
void xcp_scd_close(xcp_scd_t *c);
/* The last failure, in words. */
const char *xcp_scd_error(void);

#endif
#endif
