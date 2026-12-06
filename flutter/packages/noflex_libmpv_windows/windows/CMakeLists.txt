# SPDX-License-Identifier: AGPL-3.0-only
#
# libmpv from the libmpv-builds release packaging/libmpv/prebuilt.lock pins,
# checked against its sha256, and media_kit's ANGLE, unpacked where
# media_kit_video's CMakeLists.txt looks: ${CMAKE_BINARY_DIR}/libmpv (the DLL,
# its import library and include/mpv) and ${CMAKE_BINARY_DIR}/ANGLE.
# NOFLEX_LIBMPV_ZIP, a path, takes a local zip instead: a libmpv-builds CI
# artifact, or one built by hand.

cmake_minimum_required(VERSION 3.14)
cmake_policy(SET CMP0175 NEW)

option(MEDIA_KIT_LIBS_AVAILABLE "package:media_kit libraries are available." ON)

set(PROJECT_NAME "media_kit_libs_windows_video")
project(${PROJECT_NAME} LANGUAGES CXX)

add_compile_definitions(_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR)

if(FLUTTER_TARGET_PLATFORM STREQUAL "windows-x64")
  set(LIBMPV_ASSET "libmpv-windows-x86_64.zip")
else()
  set(LIBMPV_ASSET "libmpv-windows-arm64.zip")
endif()

# Flutter reaches this file through a symlink, and Windows takes ".." by name.
get_filename_component(PACKAGE_DIR "${CMAKE_CURRENT_SOURCE_DIR}" REALPATH)
file(READ "${PACKAGE_DIR}/../../../../packaging/libmpv/prebuilt.lock" LIBMPV_LOCK)
string(REGEX MATCH "\ntag = \"([^\"]+)\"" _ "${LIBMPV_LOCK}")
set(LIBMPV_TAG "${CMAKE_MATCH_1}")
string(REGEX MATCH "\\[assets\\.\"${LIBMPV_ASSET}\"\\]\nsha256 = \"([0-9a-f]+)\"" _ "${LIBMPV_LOCK}")
set(LIBMPV_SHA256 "${CMAKE_MATCH_1}")
if(NOT LIBMPV_TAG OR NOT LIBMPV_SHA256)
  message(FATAL_ERROR "packaging/libmpv/prebuilt.lock pins no ${LIBMPV_ASSET}")
endif()

if(DEFINED ENV{NOFLEX_LIBMPV_ZIP})
  set(LIBMPV_ARCHIVE "$ENV{NOFLEX_LIBMPV_ZIP}")
  file(SHA256 "${LIBMPV_ARCHIVE}" LIBMPV_SHA256)
else()
  set(LIBMPV_ARCHIVE "${CMAKE_BINARY_DIR}/libmpv-${LIBMPV_SHA256}.zip")
  if(NOT EXISTS "${LIBMPV_ARCHIVE}")
    set(LIBMPV_URL "https://github.com/GodTamIt/libmpv-builds/releases/download/${LIBMPV_TAG}/${LIBMPV_ASSET}")
    message(STATUS "Downloading ${LIBMPV_URL}")
    file(DOWNLOAD "${LIBMPV_URL}" "${LIBMPV_ARCHIVE}.part"
      EXPECTED_HASH SHA256=${LIBMPV_SHA256} TLS_VERIFY ON STATUS LIBMPV_STATUS)
    list(GET LIBMPV_STATUS 0 LIBMPV_CODE)
    if(NOT LIBMPV_CODE EQUAL 0)
      message(FATAL_ERROR "Downloading ${LIBMPV_URL} failed: ${LIBMPV_STATUS}")
    endif()
    file(RENAME "${LIBMPV_ARCHIVE}.part" "${LIBMPV_ARCHIVE}")
  endif()
endif()

set(LIBMPV_SRC "${CMAKE_BINARY_DIR}/libmpv")
if(NOT EXISTS "${LIBMPV_SRC}/${LIBMPV_SHA256}")
  file(REMOVE_RECURSE "${LIBMPV_SRC}")
  file(ARCHIVE_EXTRACT INPUT "${LIBMPV_ARCHIVE}" DESTINATION "${LIBMPV_SRC}")
  # media_kit_video includes "client.h" from include/ itself, as media_kit's own
  # package lays the headers out.
  file(GLOB LIBMPV_HEADERS "${LIBMPV_SRC}/include/mpv/*.h")
  file(COPY ${LIBMPV_HEADERS} DESTINATION "${LIBMPV_SRC}/include")
  file(TOUCH "${LIBMPV_SRC}/${LIBMPV_SHA256}")
endif()

# media_kit's ANGLE, which media_kit_video's OpenGL renderer draws with.
set(ANGLE_URL "https://github.com/alexmercerind/flutter-windows-ANGLE-OpenGL-ES/releases/download/v1.0.1/ANGLE.7z")
set(ANGLE_ARCHIVE "${CMAKE_BINARY_DIR}/ANGLE.7z")
set(ANGLE_SRC "${CMAKE_BINARY_DIR}/ANGLE")
if(NOT EXISTS "${ANGLE_ARCHIVE}")
  message(STATUS "Downloading ${ANGLE_URL}")
  file(DOWNLOAD "${ANGLE_URL}" "${ANGLE_ARCHIVE}.part"
    EXPECTED_MD5 e866f13e8d552348058afaafe869b1ed TLS_VERIFY ON STATUS ANGLE_STATUS)
  list(GET ANGLE_STATUS 0 ANGLE_CODE)
  if(NOT ANGLE_CODE EQUAL 0)
    message(FATAL_ERROR "Downloading ${ANGLE_URL} failed: ${ANGLE_STATUS}")
  endif()
  file(RENAME "${ANGLE_ARCHIVE}.part" "${ANGLE_ARCHIVE}")
endif()
if(NOT EXISTS "${ANGLE_SRC}/libEGL.dll")
  file(ARCHIVE_EXTRACT INPUT "${ANGLE_ARCHIVE}" DESTINATION "${ANGLE_SRC}")
endif()

set(PLUGIN_NAME "media_kit_libs_windows_video_plugin")
add_library(
  ${PLUGIN_NAME} SHARED
  "include/media_kit_libs_windows_video/media_kit_libs_windows_video_plugin_c_api.h"
  "media_kit_libs_windows_video_plugin_c_api.cpp"
)
apply_standard_settings(${PLUGIN_NAME})
set_target_properties(${PLUGIN_NAME} PROPERTIES CXX_VISIBILITY_PRESET hidden)
target_compile_definitions(${PLUGIN_NAME} PRIVATE FLUTTER_PLUGIN_IMPL)
target_include_directories(${PLUGIN_NAME} INTERFACE "${CMAKE_CURRENT_SOURCE_DIR}/include")
target_link_libraries(${PLUGIN_NAME} PRIVATE flutter flutter_wrapper_plugin)

set(
  media_kit_libs_windows_video_bundled_libraries
  "${LIBMPV_SRC}/libmpv-2.dll"
  "${ANGLE_SRC}/d3dcompiler_47.dll"
  "${ANGLE_SRC}/libEGL.dll"
  "${ANGLE_SRC}/libGLESv2.dll"
  "${ANGLE_SRC}/vk_swiftshader.dll"
  "${ANGLE_SRC}/vulkan-1.dll"
  "${ANGLE_SRC}/zlib.dll"
  PARENT_SCOPE
)
