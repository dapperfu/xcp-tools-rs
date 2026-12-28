/* xcp_vector.h - a virtual CAN channel of the Vector driver (Windows), for a
 * program with its own main loop. xcp_vector_init() in xcp.h is the
 * ready-made transport. */
#ifndef XCP_VECTOR_H
#define XCP_VECTOR_H

#if defined(_WIN32) && !defined(ARDUINO)
#define XCP_VECTOR 1

#include <stdint.h>

#define XCP_VXL_CLOSED (-1L)

typedef struct {
    long port;          /* XCP_VXL_CLOSED when closed */
    uint64_t mask;      /* the channel */
    void *received;     /* event object, signalled when a frame arrives */
} xcp_vxl_t;

/* The number in "vector1", "vector2"; 0 for the name of another interface. */
int xcp_vxl_channel(const char *ifname);
/* Open the channel; other programs may use it at the same time. Loads
 * vxlapi64.dll from the program's folder, System32 or an installed CANape.
 * 0 on success; otherwise xcp_vxl_error() says why. */
int xcp_vxl_open(xcp_vxl_t *c, const char *ifname);
/* Send up to 8 bytes. An id above 0x7FF is sent as an extended one. */
int xcp_vxl_send(xcp_vxl_t *c, uint32_t id, const uint8_t *data, uint16_t len);
/* Next received frame with this id: its length, 0 if there is none, <0 if
 * the driver fails. */
int xcp_vxl_frame(xcp_vxl_t *c, uint32_t id, uint8_t data[8]);
/* Wait for a frame. Take all frames with xcp_vxl_frame() before. */
void xcp_vxl_wait(xcp_vxl_t *c, int timeout_ms);
void xcp_vxl_close(xcp_vxl_t *c);
/* The last failure, in words. */
const char *xcp_vxl_error(void);

#endif
#endif
