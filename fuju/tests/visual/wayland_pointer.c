/* Send one left click to the isolated wlroots compositor's absolute pointer. */
#include <errno.h>
#include <linux/input-event-codes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

#include "virtual-pointer.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;

static void registry_global(void *data, struct wl_registry *registry, uint32_t name,
                            const char *interface, uint32_t version) {
    (void)data;
    if (version >= 1 && strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0) {
        manager = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
    }
}

static void registry_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static uint32_t clock_ms(void) {
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    return (uint32_t)(time.tv_sec * 1000 + time.tv_nsec / 1000000);
}

int main(int argc, char **argv) {
    if (argc != 5) return 2;
    uint32_t coordinates[4];
    for (int i = 0; i < 4; i++) {
        char *end;
        errno = 0;
        unsigned long number = strtoul(argv[i + 1], &end, 10);
        if (errno || end == argv[i + 1] || *end || number > UINT32_MAX) return 2;
        coordinates[i] = (uint32_t)number;
    }
    if (coordinates[0] >= coordinates[2] || coordinates[1] >= coordinates[3]) return 2;
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 1;
    struct wl_registry *registry = wl_display_get_registry(display);
    static const struct wl_registry_listener listener = {registry_global, registry_remove};
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !manager) {
        fputs("The compositor does not advertise the virtual pointer protocol.\n", stderr);
        return 1;
    }
    struct zwlr_virtual_pointer_v1 *pointer = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    if (wl_display_roundtrip(display) < 0) return 1;
    /* Give Sway time to attach the new input device to its headless seat. */
    usleep(160000);
    zwlr_virtual_pointer_v1_motion_absolute(pointer, clock_ms(), coordinates[0], coordinates[1], coordinates[2], coordinates[3]);
    zwlr_virtual_pointer_v1_frame(pointer);
    if (wl_display_roundtrip(display) < 0) return 1;
    usleep(80000);
    for (int pressed = 1; pressed >= 0; pressed--) {
        zwlr_virtual_pointer_v1_button(pointer, clock_ms(), BTN_LEFT, (uint32_t)pressed);
        zwlr_virtual_pointer_v1_frame(pointer);
        if (wl_display_roundtrip(display) < 0) return 1;
        usleep(80000);
    }
    zwlr_virtual_pointer_v1_destroy(pointer);
    zwlr_virtual_pointer_manager_v1_destroy(manager);
    wl_registry_destroy(registry);
    wl_display_flush(display);
    wl_display_disconnect(display);
    return 0;
}
