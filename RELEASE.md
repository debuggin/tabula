**Breaking change** — `change` no longer accepts `text` to replace an entire memory.
To edit a memory, pass the exact passage in `old` and its replacement in `new`.
The passage must appear exactly once.

For every similar memory, Tabula now gives the same advice — compare the two memories
and merge them only if they say the same thing, keeping the user's words from both.
The hook that prompts agents to save rulings now asks only once for the same words.
