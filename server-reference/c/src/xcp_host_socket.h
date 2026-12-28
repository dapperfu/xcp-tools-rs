/* xcp_host_socket.h - BSD sockets on Unix and Winsock on Windows, for the
 * ports that run on a PC. Not used on targets. */
#ifndef XCP_HOST_SOCKET_H
#define XCP_HOST_SOCKET_H

#if (defined(__unix__) || defined(__APPLE__) || defined(_WIN32)) && !defined(ARDUINO)
#define XCP_HOST_SOCKETS 1

#include <stdint.h>
#include <sys/types.h>

#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
typedef SOCKET xcp_sock_t;
typedef int xcp_sock_len_t;     /* length argument of send() */
#define XCP_NO_SOCK INVALID_SOCKET
#define xcp_sock_poll(fds, n, ms) WSAPoll((fds), (ULONG)(n), (ms))
#define xcp_sock_close closesocket

/* Winsock must be started before the first socket. */
static inline int xcp_sock_start(void)
{
    WSADATA data;
    return WSAStartup(MAKEWORD(2, 2), &data) == 0 ? 0 : -1;
}
static inline int xcp_sock_again(void)
{
    return WSAGetLastError() == WSAEWOULDBLOCK;
}
static inline int xcp_sock_interrupted(void)
{
    return WSAGetLastError() == WSAEINTR;
}
static inline void xcp_sock_nonblock(xcp_sock_t s)
{
    u_long on = 1;
    ioctlsocket(s, (long)FIONBIO, &on);
}
#else
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <poll.h>
#include <unistd.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <sys/socket.h>
typedef int xcp_sock_t;
typedef size_t xcp_sock_len_t;
#define XCP_NO_SOCK (-1)
#define xcp_sock_poll(fds, n, ms) poll((fds), (nfds_t)(n), (ms))
#define xcp_sock_close close

static inline int xcp_sock_start(void)
{
    return 0;
}
static inline int xcp_sock_again(void)
{
    return errno == EAGAIN || errno == EWOULDBLOCK;
}
static inline int xcp_sock_interrupted(void)
{
    return errno == EINTR;
}
static inline void xcp_sock_nonblock(xcp_sock_t s)
{
    fcntl(s, F_SETFL, fcntl(s, F_GETFL, 0) | O_NONBLOCK);
}
#endif

#ifndef MSG_NOSIGNAL
#  define MSG_NOSIGNAL 0
#endif

#endif
#endif
