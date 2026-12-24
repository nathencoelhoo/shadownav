cmake_minimum_required(VERSION 3.16)
project(shadownav_pricer LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

option(SN_WERROR "Treat warnings as errors" OFF)
set(SN_SANITIZE "" CACHE STRING "Sanitizers to enable, e.g. address,undefined or thread")
find_package(Threads REQUIRED)

# Header-only core. -ffp-contract=off forbids fused multiply-add contraction so
# results do not depend on the target's FMA support; fast-math is never enabled.
add_library(sn_core INTERFACE)
target_include_directories(sn_core INTERFACE ${CMAKE_CURRENT_SOURCE_DIR}/include)
target_link_libraries(sn_core INTERFACE Threads::Threads)
if(CMAKE_CXX_COMPILER_ID MATCHES "GNU|Clang")
  target_compile_options(sn_core INTERFACE -ffp-contract=off -Wall -Wextra -Wpedantic)
  if(SN_WERROR)
    target_compile_options(sn_core INTERFACE -Werror)
  endif()
endif()

if(SN_SANITIZE AND CMAKE_CXX_COMPILER_ID MATCHES "GNU|Clang")
  target_compile_options(sn_core INTERFACE -fsanitize=${SN_SANITIZE} -fno-omit-frame-pointer -g)
  target_link_options(sn_core INTERFACE -fsanitize=${SN_SANITIZE})
endif()

add_executable(shadownav-pricer src/main.cpp)
target_link_libraries(shadownav-pricer PRIVATE sn_core)

enable_testing()
add_executable(test_pricer tests/test_pricer.cpp)
target_link_libraries(test_pricer PRIVATE sn_core)
target_compile_definitions(test_pricer PRIVATE
  SN_FIXTURE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/../engine-rust/tests/fixtures")
add_test(NAME pricer COMMAND test_pricer)
