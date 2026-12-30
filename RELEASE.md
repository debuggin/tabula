**Breaking change** — `change` no longer accepts `text` to replace an entire memory.
To edit a memory, pass the exact passage in `old` and its replacement in `new`.
The passage must appear exactly once.

When `remember` finds a similar memory, it now asks the agent to compare the two
and merge them only if they say the same thing, keeping the user's words from both.
