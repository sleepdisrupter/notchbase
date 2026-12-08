# Heat and throttling

The Stats graph samples every two seconds from launch, whether or not the page is open, so it already holds the last two minutes when the page appears. Opening and closing the page leaves the readings alone. A gap of more than 30 seconds between readings (the computer slept) clears them, so the evenly spaced graph never joins two separate stretches.

On macOS, throttle notices follow thermal-pressure notifications as well as the two-second readings. A return to nominal pressure starts a 20-second confirmation timer. A pressure change between graph readings reads the temperatures for its notice. If subscribing fails, the two-second readings still catch the pressure.

On Windows, the graph and throttle notices share one PDH query: the ACPI temperature zones and the performance-limit counter. The worker lets PDH collect up to three samples before parking an empty query, and checks again when the notices setting changes.
