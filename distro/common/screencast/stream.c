// One short-lived PipeWire producer per approved portal session. All callbacks
// run on this process's main loop. Stdin carries complete, tightly packed BGRx
// frames. Stdout carries the node ID, followed by consumer state changes.
#define _GNU_SOURCE
#include <sys/mman.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <unistd.h>
#include <pipewire/pipewire.h>
#include <spa/param/video/format-utils.h>
#include <spa/buffer/meta.h>

static struct pw_main_loop *loop;
static struct pw_stream *stream;
static uint32_t width, height, bytes, offset, seq;
static uint8_t *incoming, *current;
static bool announced, streaming, ready;
static int64_t last;

static int64_t now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return SPA_TIMESPEC_TO_NSEC(&ts);
}

static void state_changed(void *data, enum pw_stream_state old,
                          enum pw_stream_state state, const char *error) {
    if (state == PW_STREAM_STATE_ERROR || state == PW_STREAM_STATE_UNCONNECTED) {
        pw_main_loop_quit(loop);
        return;
    }
    if (!announced && state == PW_STREAM_STATE_PAUSED) {
        printf("%u\n", pw_stream_get_node_id(stream));
        announced = true;
    }
    if (streaming != (state == PW_STREAM_STATE_STREAMING)) {
        streaming = !streaming;
        if (!streaming) ready = false;
        puts(streaming ? "start" : "pause");
    }
}

static void format_changed(void *data, uint32_t id, const struct spa_pod *param) {
    if (id != SPA_PARAM_Format || !param) return;
    uint8_t storage[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(storage, sizeof(storage));
    const struct spa_pod *params[] = {
        spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
            SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(4, 2, 8),
            SPA_PARAM_BUFFERS_blocks, SPA_POD_Int(1),
            SPA_PARAM_BUFFERS_size, SPA_POD_Int(bytes),
            SPA_PARAM_BUFFERS_stride, SPA_POD_Int(width * 4),
            SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(1 << SPA_DATA_MemFd)),
        spa_pod_builder_add_object(&b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
            SPA_PARAM_META_type, SPA_POD_Id(SPA_META_Header),
            SPA_PARAM_META_size, SPA_POD_Int(sizeof(struct spa_meta_header))),
    };
    pw_stream_update_params(stream, params, 2);
}

// WebRTC imports explicit MemFd buffers. Letting PipeWire allocate its
// default MemPtr buffers works for local readers but leaves Brave blank.
struct mapping { int fd; void *address; };

static void add_buffer(void *data, struct pw_buffer *out) {
    if (!out->buffer->n_datas) goto fail;
    struct spa_data *dst = &out->buffer->datas[0];
    struct mapping *map = malloc(sizeof(*map));
    if (!map) goto fail;
    map->fd = memfd_create("senin-screen", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    if (map->fd < 0 || ftruncate(map->fd, bytes) < 0 ||
        fcntl(map->fd, F_ADD_SEALS, F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL) < 0)
        goto cleanup;
    map->address = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_SHARED, map->fd, 0);
    if (map->address == MAP_FAILED) goto cleanup;
    out->user_data = map;
    dst->type = SPA_DATA_MemFd;
    dst->flags = SPA_DATA_FLAG_READWRITE;
    dst->fd = map->fd;
    dst->mapoffset = 0;
    dst->maxsize = bytes;
    dst->data = map->address;
    return;
cleanup:
    if (map->fd >= 0) close(map->fd);
    free(map);
fail:
    pw_main_loop_quit(loop);
}

static void remove_buffer(void *data, struct pw_buffer *out) {
    struct mapping *map = out->user_data;
    if (!map) return;
    munmap(map->address, bytes);
    close(map->fd);
    free(map);
    out->user_data = NULL;
}

static void process(void *data) {
    if (!ready) return;
    struct pw_buffer *out = pw_stream_dequeue_buffer(stream);
    if (!out) return;
    struct spa_buffer *buffer = out->buffer;
    if (!buffer->n_datas || !buffer->datas[0].data || buffer->datas[0].maxsize < bytes) {
        pw_main_loop_quit(loop);
        return;
    }
    struct spa_data *dst = &buffer->datas[0];
    struct spa_meta_header *header = spa_buffer_find_meta_data(buffer, SPA_META_Header, sizeof(*header));
    last = now();
    if (header) *header = (struct spa_meta_header){ .pts = last, .seq = seq++ };
    memcpy(dst->data, current, bytes);
    *dst->chunk = (struct spa_chunk){ .size = bytes, .stride = width * 4 };
    pw_stream_queue_buffer(stream, out);
}

static void input(void *data, int fd, uint32_t mask) {
    ssize_t n = read(fd, incoming + offset, bytes - offset);
    if (n < 0 && (errno == EAGAIN || errno == EINTR)) return;
    if (n <= 0) {
        pw_main_loop_quit(loop);
        return;
    }
    offset += n;
    if (offset == bytes) {
        uint8_t *tmp = current;
        current = incoming;
        incoming = tmp;
        offset = 0;
        ready = true;
        if (streaming) pw_stream_trigger_process(stream);
    }
}

// Reuse the last frame for a static desktop without reading back the GPU.
static void refresh(void *data, uint64_t count) {
    if (ready && streaming && now() - last >= 500000000) pw_stream_trigger_process(stream);
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    width = strtoul(argv[1], NULL, 10);
    height = strtoul(argv[2], NULL, 10);
    if (!width || !height || width > 8192 || height > 8192) return 2;
    bytes = width * height * 4;
    incoming = malloc(bytes);
    current = malloc(bytes);
    if (!incoming || !current) return 1;
    setbuf(stdout, NULL);
    pw_init(NULL, NULL);
    loop = pw_main_loop_new(NULL);
    if (!loop) return 1;
    struct pw_loop *events = pw_main_loop_get_loop(loop);
    static const struct pw_stream_events callbacks = {
        PW_VERSION_STREAM_EVENTS, .state_changed = state_changed,
        .param_changed = format_changed, .process = process,
        .add_buffer = add_buffer, .remove_buffer = remove_buffer,
    };
    stream = pw_stream_new_simple(events, "Senin Desktop",
        pw_properties_new(PW_KEY_MEDIA_CLASS, "Video/Source", PW_KEY_MEDIA_ROLE, "Screen",
                          PW_KEY_NODE_NAME, "senin.screencast", NULL), &callbacks, NULL);
    if (!stream) return 1;
    uint8_t storage[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(storage, sizeof(storage));
    const struct spa_pod *format = spa_format_video_raw_build(&b, SPA_PARAM_EnumFormat,
        &SPA_VIDEO_INFO_RAW_INIT(.format = SPA_VIDEO_FORMAT_BGRx,
            .size = SPA_RECTANGLE(width, height), .framerate = SPA_FRACTION(30, 1)));
    if (pw_stream_connect(stream, PW_DIRECTION_OUTPUT, PW_ID_ANY,
            PW_STREAM_FLAG_DRIVER | PW_STREAM_FLAG_ALLOC_BUFFERS, &format, 1) < 0) return 1;
    struct spa_source *pipe = pw_loop_add_io(events, STDIN_FILENO, SPA_IO_IN | SPA_IO_HUP | SPA_IO_ERR, false, input, NULL);
    struct spa_source *timer = pw_loop_add_timer(events, refresh, NULL);
    struct timespec interval = { .tv_nsec = 500000000 };
    if (!timer || !pipe || pw_loop_update_timer(events, timer, &interval, &interval, false) < 0) return 1;
    int result = pw_main_loop_run(loop);
    pw_loop_destroy_source(events, timer);
    pw_loop_destroy_source(events, pipe);
    pw_stream_destroy(stream);
    pw_main_loop_destroy(loop);
    pw_deinit();
    free(incoming);
    free(current);
    return result < 0;
}
