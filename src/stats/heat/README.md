# Heat and throttling

The Stats graph samples every two seconds while visible. Closing the page clears the sample history so reopening starts a new, evenly spaced graph.

On macOS, throttle notices follow thermal-pressure notifications. A return to nominal pressure starts a 20-second confirmation timer. The notice reads temperatures when a throttling spell starts or ends. If subscribing fails, the worker can read pressure on the normal two-second timer.

On Windows, throttle notices use the PDH performance-limit counter. The visible graph registers ACPI temperature counters. When the graph is closed, a notice checks the temperature once when a throttling spell starts or ends. The worker lets PDH collect up to three samples before parking an empty query, and checks again when demand changes. With both the graph and notices off, either platform waits until demand returns.
