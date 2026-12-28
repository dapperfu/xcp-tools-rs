cmake_minimum_required(VERSION 3.13)
project(xcp_server C)

set(CMAKE_C_STANDARD 99)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE RelWithDebInfo)
endif()

# Core library. Consumers add their own xcp_cfg.h directory to the include
# path of this target (or pass -D overrides) to configure it.
add_library(xcp STATIC src/xcp_core.c src/xcp_posix.c src/xcp_symbols.c src/xcp_socketcan.c src/xcp_socketcand.c
  src/xcp_vector.c)
target_include_directories(xcp PUBLIC src)
if(WIN32)
  target_link_libraries(xcp PUBLIC ws2_32)
endif()
target_compile_options(xcp PRIVATE -Wall -Wextra -Wpedantic -Wshadow -Wconversion)

# On Windows: addresses below 4 GiB that stay as linked, for the same reason as
# -no-pie, and -static for programs without DLLs.
if(MINGW)
  set(XCP_HOST_LINK -static
    -Wl,--image-base,0x400000,--disable-dynamicbase,--disable-high-entropy-va)
  set(XCP_HOST_LIBS winmm ws2_32)
endif()

if(UNIX OR MINGW)
  # Host demo ECU. Non-PIE so symbol addresses fit XCP's 32-bit address and
  # match the .map/ELF; -fdata-sections gives every variable its own map line
  # (address + size); -g keeps DWARF types for A2L generation.
  target_include_directories(xcp PUBLIC examples/posix_demo)
  add_executable(xcp_demo examples/posix_demo/main.c)
  target_compile_options(xcp_demo PRIVATE -g -fno-pie -fdata-sections -Wall -Wextra)
  target_link_options(xcp_demo PRIVATE -no-pie ${XCP_HOST_LINK} -Wl,-Map,${CMAKE_BINARY_DIR}/xcp_demo.map)
  target_link_libraries(xcp_demo PRIVATE xcp m ${XCP_HOST_LIBS})
endif()

if(CMAKE_SYSTEM_NAME STREQUAL "Linux" OR MINGW)
  add_executable(xcp_demo_can examples/posix_demo/can_demo.c src/xcp_core.c src/xcp_symbols.c
    src/xcp_socketcan.c src/xcp_socketcand.c src/xcp_vector.c)
  target_include_directories(xcp_demo_can PRIVATE src)
  target_compile_definitions(xcp_demo_can PRIVATE XCP_MAX_CTO=8 XCP_MAX_DTO=8 XCP_ENABLE_TIMESTAMP=1)
  target_compile_options(xcp_demo_can PRIVATE -g -fno-pie -fdata-sections -Wall -Wextra)
  target_link_options(xcp_demo_can PRIVATE -no-pie ${XCP_HOST_LINK} -Wl,-Map,${CMAKE_BINARY_DIR}/xcp_demo_can.map)
  target_link_libraries(xcp_demo_can PRIVATE ${XCP_HOST_LIBS})
endif()

# Tests: `ctest --test-dir build`
enable_testing()
if(UNIX OR MINGW)
  add_executable(test_core tests/test_core.c src/xcp_core.c src/xcp_symbols.c src/xcp_socketcan.c)
  target_include_directories(test_core PRIVATE src)
  target_compile_definitions(test_core PRIVATE
    XCP_CFG_HEADER="${CMAKE_SOURCE_DIR}/tests/test_cfg.h")
  target_link_options(test_core PRIVATE ${XCP_HOST_LINK})
  add_test(NAME core COMMAND test_core)
  find_package(Python3 COMPONENTS Interpreter)
  if(Python3_FOUND)
    add_test(NAME demo COMMAND ${Python3_EXECUTABLE} ${CMAKE_SOURCE_DIR}/tests/test_demo.py
      $<TARGET_FILE:xcp_demo> ${CMAKE_BINARY_DIR}/xcp_demo.map)
  endif()
endif()
if(TARGET xcp_demo_can)
  find_package(Python3 COMPONENTS Interpreter)
  if(Python3_FOUND)
    add_test(NAME socketcand COMMAND ${Python3_EXECUTABLE}
      ${CMAKE_SOURCE_DIR}/tests/test_socketcand.py $<TARGET_FILE:xcp_demo_can>)
    if(MINGW)
      # Skipped where the Vector driver is not installed.
      add_test(NAME vector COMMAND ${Python3_EXECUTABLE}
        ${CMAKE_SOURCE_DIR}/tests/test_vector.py $<TARGET_FILE:xcp_demo_can>)
      set_tests_properties(vector PROPERTIES SKIP_RETURN_CODE 77)
    endif()
  endif()
endif()
