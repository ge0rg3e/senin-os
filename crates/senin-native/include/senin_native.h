#ifndef SENIN_NATIVE_H
#define SENIN_NATIVE_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef struct SeninClient SeninClient;
typedef struct SeninConfigure { uint32_t serial, width, height; } SeninConfigure;
typedef struct SeninEvent {
    uint32_t kind, serial, width, height, key, modifiers, text_len;
    int32_t x, y, lines;
    uint8_t pressed, focused;
    char text[256];
} SeninEvent;

enum { SENIN_EVENT_CONFIGURE=1, SENIN_EVENT_FOCUS=2, SENIN_EVENT_MOTION=3,
       SENIN_EVENT_BUTTON=4, SENIN_EVENT_SCROLL=5, SENIN_EVENT_KEY=6,
       SENIN_EVENT_CLOSE=7, SENIN_EVENT_CONTEXT_MENU=8, SENIN_EVENT_MIDDLE_CLICK=9,
       SENIN_EVENT_CLIPBOARD=10, SENIN_EVENT_SETTINGS=11 };
enum { SENIN_KEY_TEXT=0, SENIN_KEY_NAMED=1 };
enum { SENIN_ACTION_MOVE=1, SENIN_ACTION_MINIMIZE=2,
       SENIN_ACTION_MAXIMIZE=3, SENIN_ACTION_CLOSE=4 };

uint32_t senin_native_abi_version(void);
int32_t senin_client_connect(const char *socket_path, const char *title,
                             uint8_t client_decorations, SeninClient **out_client,
                             SeninConfigure *out_configure);
int32_t senin_client_wait_event(SeninClient *client, SeninEvent *out_event);
int32_t senin_client_present(SeninClient *client, uint32_t serial,
                             uint32_t width, uint32_t height, const uint8_t *rgba,
                             uint32_t rgba_len);
int32_t senin_client_present_region(SeninClient *client, uint32_t serial,
                                    uint32_t x, uint32_t y, uint32_t width,
                                    uint32_t height, const uint8_t *rgba,
                                    uint32_t rgba_len);
int32_t senin_client_window_action(SeninClient *client, uint8_t action);
int32_t senin_client_set_title(SeninClient *client, const char *title);
void senin_client_disconnect(SeninClient *client);
const char *senin_error_string(int32_t error);
#ifdef __cplusplus
}
#endif
#endif
