#include <stdint.h>
#include <wayland-client.h>
#include "ext-idle-notify-v1.h"

static void (*idle_callback)(void *, int);

static void idle(void *data, struct ext_idle_notification_v1 *notification) {
    idle_callback(data, 1);
}

static void resumed(void *data, struct ext_idle_notification_v1 *notification) {
    idle_callback(data, 0);
}

void *tandem_wayland_connect(void) {
    return wl_display_connect(NULL);
}

void *tandem_wayland_registry(void *display) {
    return wl_display_get_registry(display);
}

void *tandem_wayland_bind(void *registry, uint32_t name, const struct wl_interface *interface, uint32_t version) {
    return wl_registry_bind(registry, name, interface, version);
}

const struct wl_interface *tandem_idle_interface(void) {
    return &ext_idle_notifier_v1_interface;
}

void *tandem_idle_notification(void *notifier, void *seat, uint32_t version) {
    if (version >= 2)
        return ext_idle_notifier_v1_get_input_idle_notification(notifier, 1000, seat);
    return ext_idle_notifier_v1_get_idle_notification(notifier, 1000, seat);
}

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
    ((void (*)(void *, void *, uint32_t, const char *, uint32_t))data)(data, registry, name, interface, version);
}

void tandem_registry_listen(void *registry, struct wl_registry_listener *listener, void *data) {
    listener->global = global;
    listener->global_remove = NULL;
    wl_registry_add_listener(registry, listener, data);
}

void tandem_idle_listen(void *notification, void (*callback)(void *, int), void *data) {
    static const struct ext_idle_notification_v1_listener listener = { idle, resumed };
    idle_callback = callback;
    ext_idle_notification_v1_add_listener(notification, &listener, data);
}

void tandem_idle_destroy(void *notification) {
    ext_idle_notification_v1_destroy(notification);
}
