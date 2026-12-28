/*
 * Purpose: dk_xcp_transport_cfg records for tests/transport.rs, one case per CASE_* macro.
 * Rationale: The layout is copied from simulink_DEVKIT-MPC5744P dk_xcp_transport.h (version 1) so
 *            the test fails if xcp-a2l and the firmware disagree; compiled for the host and, when
 *            clang can, for big-endian PowerPC.
 * Reference: Req: XCP-014-3 (simulink_DEVKIT-MPC5744P reqs/sss/SSS-003)
 */
#include <stdint.h>

typedef struct {
    uint32_t magic;
    uint16_t version;
    uint8_t kind;
    uint8_t instance;
    uint32_t rate;
    uint32_t cro_id;
    uint32_t dto_id;
    uint8_t extended;
    uint8_t format;
    uint16_t max_cto;
    uint16_t max_dto;
    uint16_t t_ms[7];
} dk_xcp_transport_t;

typedef char size_check[(sizeof(dk_xcp_transport_t) == 40U) ? 1 : -1];

#define T { 1000U, 2000U, 0U, 10000U, 1000U, 1000U, 200U }
#define CAN(cro, dto, ext) { 0x58435054UL, 1U, 1U, 0U, 500000U, cro, dto, ext, 0U, 8U, 8U, T }
#define UART { 0x58435054UL, 1U, 2U, 1U, 115200U, 0U, 0U, 0U, 1U, 64U, 64U, T }

#if defined(CASE_CAN)
const dk_xcp_transport_t dk_xcp_transport_cfg[] = { CAN(0x7E0U, 0x7E8U, 0U), UART };
#elif defined(CASE_EXTENDED)
const dk_xcp_transport_t dk_xcp_transport_cfg[] = { CAN(0x18DA00F1UL, 0x18DAF100UL, 1U) };
#elif defined(CASE_BAD_VERSION)
const dk_xcp_transport_t dk_xcp_transport_cfg[] = { { 0x58435054UL, 2U, 1U, 0U, 500000U, 0x7E0U, 0x7E8U, 0U, 0U, 8U, 8U, T } };
#elif defined(CASE_SAME_ID)
const dk_xcp_transport_t dk_xcp_transport_cfg[] = { CAN(0x7E0U, 0x7E0U, 0U) };
#elif defined(CASE_SECTION)
/* Found by the section, with the zeroes a linker adds. */
__attribute__((used, section("xcp_tl"))) static const dk_xcp_transport_t other_name[3] = { CAN(0x7E0U, 0x7E1U, 0U) };
#endif

/* Something for the image to hold when no record is compiled (CASE_NONE). */
volatile uint32_t fixture_counter = 1U;
