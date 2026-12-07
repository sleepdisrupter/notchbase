# Sensors

The sensor worker reads camera and microphone state once per second. Microphone mute requests wake it immediately, and dropping the watcher interrupts the worker's wait.
