# Volume, brightness and media keys

The volume worker handles key presses and outside volume or mute changes. macOS follows the default device through Core Audio property listeners. Windows follows the default render endpoint through MMDevice and subscribes to endpoint volume changes. Switching outputs sets a new baseline without showing a volume notice.

The worker waits for events when native subscriptions work. If a subscription fails, it checks the volume on the existing timer. Key-hook failures have their own retry schedule.
