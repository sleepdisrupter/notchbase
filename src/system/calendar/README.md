# System calendar

Apple Calendar changes arrive through EventKit notifications. Tool edits and requests for a different date range wake the same worker. While access is pending or denied, the worker checks for permission changes. Once authorized, an hourly refresh advances the rolling query window even without edits.

On Windows the system calendar reports unavailability and returns errors for attempted edits without starting a thread.
