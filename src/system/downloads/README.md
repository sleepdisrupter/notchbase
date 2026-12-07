# Downloads

A macOS directory source or a Windows directory change notification wakes the worker when entries in Downloads change. While a partial file is present, the worker also reads sizes once a second. This detects progress, timeouts, and writes that resume after a stall without needing changes to directory entries.

A moved or replaced folder causes the watch to reopen at the original path. When folder access or a native watch is unavailable, the worker retries periodically. The macOS NSProgress subscription still supplies total byte counts when apps publish them.
