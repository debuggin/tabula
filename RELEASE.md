With the hooks installed, a short reply such as "yes" no longer brings up unrelated memories.
At a message, memories below 0.36 similarity are left out, and nothing is shown if none reaches that score.
Before an action, nothing has changed.

When Claude Code is not installed, the save reminder now asks Tabula's built-in model through the local server instead of calling Claude.
Nothing leaves the machine, though the built-in model finds fewer missed decisions than Claude.
On 272 recorded turns, it found 23 of 43 with an unsaved decision and stopped wrongly on 20 of 229 clean ones.
When Claude Code is installed, the hook still asks Claude and does not switch to the built-in model on failure.

At the end of a turn, each decision is now compared against what the agent saved in that turn, even when it saved other memories.
One reminder covers every missing decision.
If a check fails, the hook tells the agent once with the cause and the user's words.

Run the installer again (`sh deploy/install.sh put`) to get the updated hooks.
