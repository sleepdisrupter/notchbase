# Menu bar avoidance

On macOS, the watcher reads the front app's menu layout when the app, Space, or display layout changes. Where the front app supports Accessibility menu layout notifications, these also refresh the cached menu geometry. Apps that do not support the notifications keep the periodic check, as does a missing Accessibility grant. When notchbase comes to the front, the watcher keeps the previous app's layout until another app is active.
