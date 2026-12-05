# SPDX-License-Identifier: AGPL-3.0-only
#
# libmpv from the libmpv-builds release packaging/libmpv/prebuilt.lock pins,
# checked against its sha256 and bundled into the app's lib/. NOFLEX_LIBMPV_TAR,
# a path, takes a local tarball instead: a libmpv-builds CI artifact, or one
# built by hand. NOFLEX_LIBMPV=system keeps the system's libmpv, as media_kit's
# own package does: the Nix shells set it, since NixOS can't run a library built
# for Ubuntu.
#
# Flutter adds plugins in name order, so this runs before media_kit_video, and
# what it sets in the parent scope reaches it: pkg-config finds this libmpv's
# relocatable mpv.pc first, and every plugin after this one also looks for its
# libraries beside itself ($ORIGIN, the bundle's lib/), where libmpv.so.2 is.
# Flutter copies plugins into the bundle as they were built, so it's their build
# runpath that ships, which otherwise names only directories on the build machine.

cmake_minimum_required(VERSION 3.21)

option(MEDIA_KIT_LIBS_AVAILABLE "package:media_kit libraries are available." ON)

set(PROJECT_NAME "media_kit_libs_linux")
project(${PROJECT_NAME} LANGUAGES CXX)

function(noflex_bundle_libmpv)
  if(CMAKE_SYSTEM_PROCESSOR MATCHES "aarch64|arm64")
    set(asset "libmpv-linux-arm64.tar.gz")
  else()
    set(asset "libmpv-linux-x86_64.tar.gz")
  endif()

  # Flutter reaches this file through a symlink.
  get_filename_component(package "${CMAKE_CURRENT_SOURCE_DIR}" REALPATH)
  file(READ "${package}/../../../../packaging/libmpv/prebuilt.lock" lock)
  string(REGEX MATCH "\ntag = \"([^\"]+)\"" _ "${lock}")
  set(tag "${CMAKE_MATCH_1}")
  string(REGEX MATCH "\\[assets\\.\"${asset}\"\\]\nsha256 = \"([0-9a-f]+)\"" _ "${lock}")
  set(sha256 "${CMAKE_MATCH_1}")
  if(NOT tag OR NOT sha256)
    message(FATAL_ERROR "packaging/libmpv/prebuilt.lock pins no ${asset}")
  endif()

  if(DEFINED ENV{NOFLEX_LIBMPV_TAR})
    set(archive "$ENV{NOFLEX_LIBMPV_TAR}")
    file(SHA256 "${archive}" sha256)
  else()
    set(archive "${CMAKE_BINARY_DIR}/libmpv-${sha256}.tar.gz")
    if(NOT EXISTS "${archive}")
      set(url "https://github.com/GodTamIt/libmpv-builds/releases/download/${tag}/${asset}")
      message(STATUS "Downloading ${url}")
      file(DOWNLOAD "${url}" "${archive}.part"
        EXPECTED_HASH SHA256=${sha256} TLS_VERIFY ON STATUS status)
      list(GET status 0 code)
      if(NOT code EQUAL 0)
        message(FATAL_ERROR "Downloading ${url} failed: ${status}")
      endif()
      file(RENAME "${archive}.part" "${archive}")
    endif()
  endif()

  set(libmpv "${CMAKE_BINARY_DIR}/libmpv")
  if(NOT EXISTS "${libmpv}/${sha256}")
    file(REMOVE_RECURSE "${libmpv}")
    file(ARCHIVE_EXTRACT INPUT "${archive}" DESTINATION "${libmpv}")
    # The bundle gets the library under its soname, as a file, not a link to one.
    file(GLOB payload "${libmpv}/lib/libmpv.so.*.*")
    file(MAKE_DIRECTORY "${libmpv}/bundle")
    file(COPY_FILE "${payload}" "${libmpv}/bundle/libmpv.so.2")
    file(TOUCH "${libmpv}/${sha256}")
  endif()

  set(ENV{PKG_CONFIG_PATH} "${libmpv}/lib/pkgconfig:$ENV{PKG_CONFIG_PATH}")
  set(CMAKE_BUILD_RPATH "$ORIGIN" PARENT_SCOPE)
  set(media_kit_libs_linux_bundled_libraries "${libmpv}/bundle/libmpv.so.2" PARENT_SCOPE)
endfunction()

set(media_kit_libs_linux_bundled_libraries "")
if(NOT "$ENV{NOFLEX_LIBMPV}" STREQUAL "system")
  noflex_bundle_libmpv()
endif()
set(CMAKE_BUILD_RPATH "${CMAKE_BUILD_RPATH}" PARENT_SCOPE)
set(media_kit_libs_linux_bundled_libraries "${media_kit_libs_linux_bundled_libraries}" PARENT_SCOPE)

set(PLUGIN_NAME "media_kit_libs_linux_plugin")
add_library(${PLUGIN_NAME} SHARED "media_kit_libs_linux_plugin.cc")
apply_standard_settings(${PLUGIN_NAME})
set_target_properties(${PLUGIN_NAME} PROPERTIES CXX_VISIBILITY_PRESET hidden)
target_compile_definitions(${PLUGIN_NAME} PRIVATE FLUTTER_PLUGIN_IMPL)
target_include_directories(${PLUGIN_NAME} INTERFACE "${CMAKE_CURRENT_SOURCE_DIR}/include")
target_link_libraries(${PLUGIN_NAME} PRIVATE flutter)
