// SPDX-License-Identifier: AGPL-3.0-only
//
// Plays each file given with no video or audio output, as DecoderProbeService
// does, and fails unless every one reaches its end. Also fails unless this
// libmpv has what the app relies on: the AVFoundation outputs, an LGPL build,
// and the decoders it advertises to the server.

#include <stdio.h>
#include <string.h>

#include <Mpv/client.h>

static int fail(const char *what, const char *detail) {
  fprintf(stderr, "FAIL %s: %s\n", what, detail);
  return 1;
}

static int has(mpv_handle *mpv, const char *property, const char *needle) {
  char *value = mpv_get_property_string(mpv, property);
  int found = value && strstr(value, needle);
  mpv_free(value);
  return found;
}

static int play(const char *path) {
  mpv_handle *mpv = mpv_create();
  if (!mpv) return fail("mpv_create", path);
  mpv_set_option_string(mpv, "vo", "null");
  mpv_set_option_string(mpv, "ao", "null");
  mpv_set_option_string(mpv, "hwdec", "auto-copy");
  if (mpv_initialize(mpv) < 0) return fail("mpv_initialize", path);
  const char *load[] = {"loadfile", path, NULL};
  mpv_command(mpv, load);
  int result = 1;
  char *decoder = NULL;
  for (;;) {
    mpv_event *event = mpv_wait_event(mpv, 10);
    if (event->event_id == MPV_EVENT_NONE) {
      fail("timed out", path);
      break;
    }
    if (event->event_id == MPV_EVENT_PLAYBACK_RESTART && !decoder) {
      decoder = mpv_get_property_string(mpv, "hwdec-current");
    }
    if (event->event_id == MPV_EVENT_END_FILE) {
      mpv_event_end_file *end = event->data;
      if (end->reason == MPV_END_FILE_REASON_EOF) {
        result = 0;
      } else {
        fail(mpv_error_string(end->error), path);
      }
      break;
    }
  }
  printf("%s %s hwdec=%s\n", result ? "FAIL" : "ok", path,
         decoder ? decoder : "?");
  mpv_free(decoder);
  mpv_terminate_destroy(mpv);
  return result;
}

int main(int argc, char **argv) {
  mpv_handle *mpv = mpv_create();
  if (!mpv || mpv_initialize(mpv) < 0) return fail("mpv", "initialize");
  int failed = 0;
  if (mpv_set_option_string(mpv, "vo", "avfoundation") < 0)
    failed |= fail("vo", "no avfoundation output");
  if (mpv_set_option_string(mpv, "ao", "avfoundation") < 0)
    failed |= fail("ao", "no avfoundation output");
  if (!has(mpv, "mpv-configuration", "-Dgpl=false"))
    failed |= fail("licence", "not built with -Dgpl=false");
  mpv_node list;
  if (mpv_get_property(mpv, "decoder-list", MPV_FORMAT_NODE, &list) < 0) {
    failed |= fail("decoder-list", "unavailable");
  } else {
    const char *wanted[] = {"truehd", "dca", "eac3", "libdav1d", "hevc", NULL};
    for (const char **name = wanted; *name; name++) {
      int found = 0;
      for (int i = 0; i < list.u.list->num && !found; i++) {
        mpv_node_list *decoder = list.u.list->values[i].u.list;
        for (int k = 0; k < decoder->num; k++) {
          if (!strcmp(decoder->keys[k], "driver") &&
              !strcmp(decoder->values[k].u.string, *name))
            found = 1;
        }
      }
      if (!found) failed |= fail("decoder missing", *name);
    }
    mpv_free_node_contents(&list);
  }
  char *version = mpv_get_property_string(mpv, "mpv-version");
  char *ffmpeg = mpv_get_property_string(mpv, "ffmpeg-version");
  printf("%s, FFmpeg %s\n", version, ffmpeg);
  mpv_free(version);
  mpv_free(ffmpeg);
  mpv_terminate_destroy(mpv);

  for (int i = 1; i < argc; i++) failed |= play(argv[i]);
  return failed;
}
