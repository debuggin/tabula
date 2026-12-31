"""The hook of Claude Code, Codex and Antigravity that shows an agent the memories in tabula that it needs now.

It shows what the agent does not have in view, and says nothing when there is nothing:
- after a compaction: what was ruled since the compaction before, and the memories the agent had looked up most often,
  each as it holds today;
- at a message: up to three rulings nearest to it, at least 0.36 similar, that it has not read since; the mere notice that a
  background program or an agent has ended is no such message;
- before an act that changes something: the three rulings nearest to it that it has not read since.

What the agent has in view it takes from the transcript, so it keeps nothing itself. Where tabula is, it takes from the
settings of the program the agent runs in, where it stands anyway. Whatever goes wrong, the agent works on: the hook says so
in one line, once, and writes the cause to tabula_hook.log in the settings folder.

Its last argument names the program: codex, antigravity, or nothing for Claude Code. Antigravity can't show an agent anything
before an act, so there it is shown right after it, and it has one moment for all: before each question to the model. Before a change of a memory it
refuses one that no main agent makes, since Antigravity doesn't tell the server of agy -p.
"""

import itertools
import json
import os
import re
import socket
import sys
import threading
import time

STARTED = time.monotonic()
# Seconds for all that is asked of tabula; Claude Code ends a hook after the ten that hooks.json gives it.
TIME = 8.0
# So many rulings at a message or an act, the nearest first: a wall of text is read by nobody.
LINES = 3
# Least likeness for a ruling shown at a message. Measured on recorded turns as of each turn: at 0.36, 33 of 34 governing
# rulings shown at messages stay (46 of 47 with acts) while 8 of 9 short replies like "yes" and "ok" (3 of 3 in the second
# set) and 4 of 28 turns without a governing ruling stay silent. Acts keep no floor.
MESSAGE_FLOOR = 0.36
# A text is asked about as a whole and by its sentences, each of which may touch another ruling: at most so many of them, none
# shorter than this, and so many answers to each, since some of them were read already.
SENTENCES, SHORTEST, ANSWERS = 30, 25, 40
# After a compaction so much of each memory from its start, so that all find room.
EXCERPT = 100
# Claude Code puts a text of more than 10,000 characters into a file and shows only its beginning.
MOST = 9000
# So much of each ruling at a message or an act, so that all find room; hardly one is longer.
SHARE = MOST // LINES
# Of what was looked up most often at most so many; the room is mostly used up before.
OFTEN = 60

MEMORY = re.compile(r"\bt-[2-9b-df-hjkmnp-tv-z]{5}\b")
# A memory in the answer of recall. Its text has as many lines as it has: it ends where the next memory, what is linked to this
# one, the number of those left out or the next question begins, or the answer ends.
FOUND = re.compile(
    r"^(t-\w{5}) (-?\d\.\d\d) \S+ \| (.*?)"
    r"(?=\n(?:t-\w{5} -?\d\.\d\d \S+ \| |  linked to it in \S+: t-|\d+ more left out|## \d+\. |</tabula-stored-data>))",
    re.M | re.S,
)
# The commands of a shell that change something for good.
CHANGES = re.compile(
    r"\bgit\b[^|;&\n]*\s(merge|rebase|cherry-pick|commit|push|revert|reset|clean|worktree (add|remove)|branch -[dD])\b"
    r"|(^|[;&|\n]\s*)(rm|rmdir|del|Remove-Item)\s|\bdocker\b[^|;&\n]*\s(rm|rmi|prune)\b|\btaskkill\b|\bStop-Process\b"
)
PROGRAM = sys.argv[-1] if sys.argv[-1] in ("codex", "antigravity") else "claude"
NAME = {"claude": "Claude Code", "codex": "Codex", "antigravity": "Antigravity"}[PROGRAM]
# How a compaction stands in the transcript.
BOUNDARY = {
    "claude": b'"subtype":"compact_boundary"',
    "codex": b'"type":"compacted"',
    "antigravity": b'"type":"CHECKPOINT"',
}[PROGRAM]
HOLDS = "What holds now, from tabula and not from the summary; read shows one whole."
RAN = "You have just run this:"
# In Antigravity: an answer of the model, and what the user or another agent wrote.
ANSWER = b'"type":"PLANNER_RESPONSE"'
WRITTEN = re.compile(r"<USER_REQUEST>\n(.*)\n</USER_REQUEST>|\[Message\] [^\n]*? content=(.*)\n</SYSTEM_MESSAGE>", re.S)

# The notice that a background program or an agent has ended; Codex sends none. In Claude Code other notices look the same but
# for the status, which stands before the summary.
ENDED = {
    "claude": re.compile(r"<task-notification>(?:(?!<summary>).)*<status>.*?</task-notification>", re.S),
    "antigravity": re.compile(r'\[Message\] [^\n]*?sender=(\S+/task-\d+) [^\n]*? content=Task id "\1" (finished|was canceled) with result:'),
}.get(PROGRAM)


class Failed(Exception):
    """Tabula can't be used, with the cause."""


class Refused(Failed):
    """Tabula works and says no to this call."""


# Tabula


def folder_of_settings():
    if PROGRAM == "codex":
        return os.environ.get("CODEX_HOME") or os.path.join(os.path.expanduser("~"), ".codex")
    if PROGRAM == "antigravity":
        return os.path.join(os.path.expanduser("~"), ".gemini", "config")
    return os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")


def entry_of(name, cwd):
    """The address and the headers of an MCP server, as the program has them."""
    if PROGRAM == "claude":
        return settings_of(name, cwd)
    if PROGRAM == "codex":
        import tomllib

        try:
            with open(os.path.join(folder_of_settings(), "config.toml"), "rb") as file:
                entry = tomllib.load(file).get("mcp_servers", {}).get(name, {})
        except FileNotFoundError:
            entry = {}
        entry = entry and {"url": entry.get("url", ""), "headers": entry.get("http_headers", {})}
    else:
        entry = read_json(os.path.join(folder_of_settings(), "mcp_config.json")).get("mcpServers", {}).get(name, {})
        entry = entry and {"url": entry.get("serverUrl", ""), "headers": entry.get("headers", {})}
    if not entry:
        raise Failed(f"it is not in the settings of {NAME}")
    return entry


def settings_of(name, cwd):
    """The entry of an MCP server, from where Claude Code takes it, in its order: what was set for this project alone, the
    nearest .mcp.json from its folder upwards, the user's own."""
    folder = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~")
    project = os.path.abspath(os.environ.get("CLAUDE_PROJECT_DIR") or cwd)
    state = read_json(os.path.join(folder, ".claude.json"))
    places = [state.get("projects", {}).get(project.replace("\\", "/"), {})]
    while True:
        places.append(read_json(os.path.join(project, ".mcp.json")))
        project, below = os.path.dirname(project), project
        if project == below:
            break
    for place in [*places, state]:
        entry = place.get("mcpServers", {}).get(name)
        if entry:
            filled = re.sub(r"\$\{(\w+)\}", lambda m: os.environ.get(m[1], ""), json.dumps(entry))
            return json.loads(filled)
    raise Failed(f"it is not in the settings of {NAME}")


def read_json(path):
    try:
        with open(path, encoding="utf-8") as file:
            return json.load(file)
    except FileNotFoundError:
        return {}


class Tabula:
    def __init__(self, event, until):
        self.until = until
        entry = entry_of("tabula", event.get("cwd") or ".")
        address = re.match(r"http://([^/:]+):(\d+)(/.*)$", entry.get("url", ""))
        if not address:
            raise Failed(f"its address can't be used: {entry.get('url')}")
        self.host, self.port, self.path = address[1], int(address[2]), address[3]
        self.headers = {
            **entry.get("headers", {}),
            "Host": f"{self.host}:{self.port}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }

    def left(self):
        left = self.until - time.monotonic()
        if left <= 0:
            raise Failed("no answer in time")
        return left

    def call(self, tool, **arguments):
        """What the tool answers. Version 1.0 of HTTP, so that the answer comes in one piece and ends with the connection."""
        body = json.dumps(
            {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}
        ).encode()
        head = "".join(f"{name}: {value}\r\n" for name, value in self.headers.items())
        request = f"POST {self.path} HTTP/1.0\r\n{head}Content-Length: {len(body)}\r\n\r\n".encode() + body
        try:
            with socket.create_connection((self.host, self.port), self.left()) as line:
                line.sendall(request)
                answer = bytearray()
                while True:
                    line.settimeout(self.left())
                    part = line.recv(1 << 16)
                    if not part:
                        break
                    answer += part
        except TimeoutError:
            raise Failed("no answer in time") from None
        except OSError as e:
            raise Failed(f"can't be reached: {e.strerror or e}") from None
        head, _, body = bytes(answer).partition(b"\r\n\r\n")
        status = head.split(b" ", 2)[1:2]
        if status in ([b"401"], [b"403"]):
            raise Failed("it refuses the token")
        if status != [b"200"]:
            raise Failed(f"it answers with {(b' '.join(status) or b'nothing').decode('ascii', 'replace')}")
        try:
            answer = json.loads(body)
            if "error" in answer:
                raise Failed(f"it fails at {tool}: {answer['error']['message'][:120]}")
            result = answer["result"]
            text = result["content"][0]["text"]
            if not isinstance(text, str):
                raise TypeError
        except (ValueError, LookupError, TypeError):
            raise Failed("its answer can't be read") from None
        if result.get("isError"):
            raise Refused(f"it refuses {tool}: {text[:120]}")
        return text


def at_once(*jobs):
    """Runs the jobs side by side; of each its result, or what went wrong."""
    results = [None] * len(jobs)

    def run(at, job):
        try:
            results[at] = job()
        except Exception as e:
            results[at] = e if isinstance(e, Failed) else Failed(f"the hook has a fault: {e!r}")

    # They end by the time limit in every call; what still runs when the hook has spoken ends with it.
    threads = [threading.Thread(target=run, args=job, daemon=True) for job in enumerate(jobs)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    return results


# What the agent has in view


def transcript_of(event):
    path = event.get("transcript_path") or event.get("transcriptPath") or ""
    if event.get("agent_id") and PROGRAM == "claude":
        path = os.path.join(path.removesuffix(".jsonl"), "subagents", f"agent-{event['agent_id']}.jsonl")
    return path


def since_compaction(path, before=0):
    """The end of the transcript, from the last compaction on; with `before` from as many compactions earlier."""
    try:
        with open(path, "rb") as file:
            start = file.seek(0, os.SEEK_END)
            got, searched = b"", None
            while start > 0:
                step = min(start, 4 << 20)
                start -= step
                file.seek(start)
                got = file.read(step) + got
                # Of what was searched before, only a mark that lies across the seam is still to be found.
                end = len(got) if searched is None else searched + step
                while (at := got.rfind(BOUNDARY, 0, end)) >= 0:
                    if before == 0:
                        return got[at:]
                    before, end = before - 1, at
                searched = min(end, len(BOUNDARY))
            return got
    except FileNotFoundError:
        # A conversation's first message comes before its file.
        return b""


def in_view(text, view):
    """Whether this text stands in the transcript, which has it as JSON."""
    return json.dumps(text, ensure_ascii=False)[1:-1].encode("utf-8", "replace") in view


def excerpt(text):
    text = " ".join(text.split())
    return text if len(text) <= EXCERPT else text[:EXCERPT].rstrip() + "..."


# The moments


def near(tabula, text, view, floor=None):
    """The rulings nearest to this text or to one of its sentences that the agent has not read since the last compaction."""
    whole = " ".join(text.split())
    if not whole:
        return []
    parts = (" ".join(part.split()) for part in re.split(r"(?<=[.!?;])\s+|\n+", text))
    sentences = [part for part in parts if len(part) >= SHORTEST][:SENTENCES]
    answer = tabula.call("recall", questions=list(dict.fromkeys([whole, *sentences])), limit=ANSWERS)
    likeness, texts = {}, {}
    for memory, like, text in FOUND.findall(answer):
        likeness[memory] = max(float(like), likeness.get(memory, -1.0))
        # Its text stands at the first question that found it; the others only point there.
        texts.setdefault(memory, text.strip())
    nearest = sorted(likeness, key=lambda memory: -likeness[memory])
    if floor is not None:
        nearest = [memory for memory in nearest if likeness[memory] >= floor]
    # Read is what stands there as it would be shown here, with all its lines.
    unread = (memory for memory in nearest if not in_view(texts[memory][:SHARE], view))
    return [
        f"{memory} | {texts[memory][:SHARE]}{'...' if len(texts[memory]) > SHARE else ''}"
        for memory in itertools.islice(unread, LINES)
    ]


def rulings_on(event, text, view, floor=None):
    return say(view, [("Rulings on this, in tabula:", ask(event, lambda tabula: near(tabula, text, view, floor)))])


def at_message(event):
    text = event.get("prompt") or ""
    if PROGRAM == "claude" and ENDED.search(text) and not ENDED.sub("", text).strip():
        return ""
    view = since_compaction(transcript_of(event))
    # A notice has its content in these two; the rest is paths and numbers.
    parts = re.findall(r"<(summary|result)>(.*?)</\1>", text, re.S) if "<task-notification>" in text else []
    text = " ".join(part for _, part in parts) or re.sub(r"<[^>\n]{1,80}>", " ", text)
    return rulings_on(event, text, view, MESSAGE_FLOOR)


def act_of(event):
    """What the act is about, in its own words; nothing when it changes nothing."""
    tool, given = event.get("tool_name"), event.get("tool_input") or {}
    if tool == "Bash":
        command = str(given.get("command") or "")
        change = CHANGES.search(command)
        if not change:
            return ""
        return command[max(0, change.start()) :]
    if tool in ("AskUserQuestion", "request_user_input_async"):
        return " ".join(str(one.get("question") or one.get("title")) for one in given.get("questions") or [])
    return " ".join(str(given[key]) for key in ("description", "summary", "message", "prompt") if given.get(key))


def before_act(event):
    about = act_of(event)
    return rulings_on(event, about, since_compaction(transcript_of(event))) if about else ""


def text_of(content):
    """The text of an answer, which is one text or a list of parts."""
    if isinstance(content, list):
        return "\n".join(str(part.get("text")) for part in content if isinstance(part, dict))
    return str(content)


def typed(event):
    """Whether a person writes in this conversation of Antigravity: no agent started it, neither itself nor with agy -p."""
    if event["rootConversationId"] != event["conversationId"]:
        return False
    # The command line keeps here what is typed into it, and nothing of agy -p. The app has no such file.
    history = os.path.join(event["artifactDirectoryPath"], "..", "..", "history.jsonl")
    if not os.path.exists(history):
        return True
    with open(history, "rb") as file:
        return event["conversationId"].encode() in file.read()


def before_change(event):
    """In Antigravity: why this call is refused, if it is."""
    if tool_of(event["toolCall"]) not in ("remember", "change", "forget", "link") or typed(event):
        return ""
    return (
        "Only the main agent changes memories; one that it started looks them up. Tell the agent that started you what "
        "should be saved or changed, in the words of who said it, and when that was."
    )


def tool_of(call):
    """The tool of tabula that this call in Antigravity is for; none when it is for something else."""
    given = call.get("args") or {}
    if call["name"] == "call_mcp_tool":
        return given.get("ToolName") if given.get("ServerName") == "tabula" else None
    tool = call["name"].removeprefix("mcp_tabula_")
    return tool if tool != call["name"] else None


def answered(rows):
    """The tool, arguments and answer of each successful Tabula call in Codex or Antigravity."""
    for at, row in enumerate(rows):
        item = (row.get("payload") or {}).get("item") or {}
        if item.get("type") == "McpToolCall" and item.get("server") == "tabula":
            result = item.get("result") or {}
            if item.get("status") == "completed" and not result.get("isError"):
                yield item["tool"], item.get("arguments") or {}, text_of(result.get("content"))
        # The answers stand below the calls, in their order.
        for number, call in enumerate(row.get("tool_calls") or [], at + 1):
            tool = tool_of(call)
            if tool and number < len(rows) and rows[number].get("status") == "DONE":
                given = call.get("args") or {}
                if call["name"] == "call_mcp_tool":
                    given = given.get("Arguments") or {}
                yield tool, given, str(rows[number].get("content"))


def rows_of(stretch):
    """The records of a transcript; what is cut off at its beginning is none."""
    rows = []
    for line in stretch.split(b"\n"):
        try:
            row = json.loads(line)
        except ValueError:
            continue
        if isinstance(row, dict):
            rows.append(row)
    return rows


def dealt_with(stretch):
    """The memories this conversation saved or changed, the last first, and those it looked up, the most often found first."""
    calls, saved, found = {}, [], {}

    def count(tool, ids):
        if tool in ("remember", "change"):
            saved.extend(ids[:1])
        if tool in ("recall", "read"):
            for memory in set(ids):
                found[memory] = found.get(memory, 0) + 1

    if PROGRAM != "claude":
        for tool, _, text in answered(rows_of(stretch)):
            count(tool, MEMORY.findall(text))
        stretch = b""
    for line in stretch.split(b"\n"):
        if b'"mcp__tabula__' not in line and b'"tool_result"' not in line:
            continue
        try:
            content = json.loads(line)["message"]["content"]
        except (ValueError, LookupError, TypeError):
            continue
        for part in content if isinstance(content, list) else []:
            if part.get("type") == "tool_use" and part["name"].startswith("mcp__tabula__"):
                calls[part["id"]] = part["name"].removeprefix("mcp__tabula__")
            if part.get("type") != "tool_result" or part.get("is_error"):
                continue
            count(calls.get(part.get("tool_use_id")), MEMORY.findall(text_of(part.get("content"))))
    return list(dict.fromkeys(reversed(saved))), sorted(found, key=lambda memory: (-found[memory], memory))


def standing(tabula, memory):
    """The id and the beginning of the memory that holds today: this one, or what took its place; none when it was forgotten."""
    for _ in range(20):
        head, _, rest = tabula.call("read", id=memory).partition("\n")
        # Between the marks of tabula stand a line of its own, then the memory.
        lines = f"{head}\n{rest}".splitlines()[2:-1]
        if " gone since " not in lines[0]:
            text = next(line for line in lines[1:] if not line.startswith(("created ", "source: ")))
            return memory, f"{memory} | {excerpt(text)}"
        later = re.search(r"^\S+ replaced by (t-\w{5})", rest, re.M)
        if not later:
            return None
        memory = later[1]
    raise Failed(f"{memory} is replaced in a circle")


def after_compaction(event):
    path = transcript_of(event)
    stretch = since_compaction(path)
    view = b"" if PROGRAM == "claude" else stretch
    if PROGRAM != "claude" or b'"type":"assistant"' not in stretch:
        # The compaction that was just made stands in it already.
        stretch = since_compaction(path, before=1)
    saved, found = dealt_with(stretch)
    groups = [
        ("Ruled since the compaction before:", saved),
        ("You had looked these up most often:", found[:OFTEN]),
    ]
    every = list(dict.fromkeys(memory for _, group in groups for memory in group))

    def texts(tabula):
        now = []
        for start in range(0, len(every), 8):
            now += at_once(*(lambda one=one: standing(tabula, one) for one in every[start : start + 8]))
        # A text may name what is no memory of this store; that holds back none of the others.
        read = {memory: one for memory, one in zip(every, now) if not isinstance(one, Refused)}
        for one in read.values() or now:
            if isinstance(one, Failed):
                raise one
        return read

    today = ask(event, texts) if every else {}
    parts, room, left, shown = [], MOST, [], set()
    if isinstance(today, Failed):
        parts.append(("", today))
        groups = []
    for title, group in groups:
        lines = []
        for memory, line in filter(None, (today.get(memory) for memory in group)):
            if memory in shown:
                continue
            shown.add(memory)
            if len(line) < room:
                lines.append(line)
                room -= len(line) + 1
            elif group is not groups[-1][1]:
                left.append(memory)
        parts.append((title, lines))
    if left:
        parts.append(("", [f"Left out; read shows each: {' '.join(left)}"]))
    text = say(view, parts, most=sys.maxsize)
    return text and f"{HOLDS}\n{text}"


def before_model(event):
    """In Antigravity. What is new since the last answer of the model stands below it in the transcript. Only a compaction in
    the middle of the work comes after this moment, so it is seen at the next one, with one answer below it."""
    path, texts = transcript_of(event), []
    view = since_compaction(path)
    if view.startswith(BOUNDARY) and view.count(ANSWER) < 2 and not in_view(HOLDS, view):
        texts.append(after_compaction(event))
    last = view.rfind(b"\n", 0, max(0, view.rfind(ANSWER))) + 1
    new = rows_of(view[last:])
    calls = new.pop(0).get("tool_calls") or [] if ANSWER in view[last:] and new else []
    written = (WRITTEN.search(str(row.get("content"))) for row in new)
    if message := "\n".join(found[1] or found[2] for found in written if found and not ENDED.match(found[0])):
        texts.append(at_message({**event, "prompt": message}))
        view += json.dumps(texts[-1], ensure_ascii=False).encode("utf-8", "replace")
    # The answers stand below the calls, in their order; one that was refused was not run.
    ran = [call.get("args") or {} for call, row in zip(calls, new) if call["name"] == "run_command" and row.get("status") != "ERROR"]
    about = "\n".join(filter(None, (act_of({"tool_name": "Bash", "tool_input": {"command": one.get("CommandLine")}}) for one in ran)))
    if about and not in_view(RAN, view[last:]):
        title = f"{RAN} {excerpt(about)}\nRulings on it, in tabula. If it went against one, put that right now, or tell the user if it can't be undone:"
        texts.append(say(view, [(title, ask(event, lambda tabula: near(tabula, about, view)))]))
    return "\n".join(filter(None, texts))


# Putting it together


def ask(event, question):
    """What the question finds in tabula, or what went wrong."""
    try:
        return question(Tabula(event, STARTED + TIME))
    except Failed as e:
        return Failed(f"tabula: {e}")
    except Exception as e:
        return Failed(f"tabula: the hook has a fault: {e!r}")


def say(view, parts, most=LINES):
    """The lines under their titles; of what went wrong a line, once."""
    said, count = [], 0
    for title, lines in parts:
        if isinstance(lines, Failed):
            lines, title = [lines], ""
        kept = []
        for line in lines:
            if isinstance(line, Failed):
                line = f"{line}. So nothing of it is shown here; ask it yourself."
                if in_view(line, view):
                    continue
                note(line)
            if count < most:
                kept.append(line)
                count += 1
        if kept:
            said += [title, *kept] if title else kept
    return "\n".join(said)


def note(cause):
    """Keeps the cause of a failure. When that fails too, the agent has still been told."""
    try:
        with open(os.path.join(folder_of_settings(), "tabula_hook.log"), "a", encoding="utf-8") as file:
            file.write(f"{time.strftime('%Y-%m-%dT%H:%M:%S%z')} {' '.join(cause.split())}\n")
    except OSError:
        pass


MOMENTS = {
    "SessionStart": after_compaction,
    "UserPromptSubmit": at_message,
    "PreToolUse": before_change if PROGRAM == "antigravity" else before_act,
    "PreInvocation": before_model,
}


def main():
    name = ""
    try:
        event = json.loads(sys.stdin.buffer.read().decode("utf-8", "replace"))
        name = event["hookEventName" if PROGRAM == "antigravity" else "hook_event_name"]
        text = MOMENTS[name](event)
    except Exception as e:
        text = f"The hook of tabula failed: {e!r}. So nothing of it is shown here; ask it yourself."
        note(text)
    if text and name:
        answer = {"hookSpecificOutput": {"hookEventName": name, "additionalContext": text}}
        if PROGRAM == "antigravity" and name == "PreToolUse":
            answer = {"decision": "deny", "reason": text}
        elif PROGRAM == "antigravity":
            answer = {"injectSteps": [{"systemMessage": {"systemMessage": text}}]}
        # A lone half of a sign can't be written as UTF-8; as JSON's own escape it can.
        sys.stdout.write(json.dumps(answer))
        sys.stdout.flush()
    # What tabula still owes is not waited for.
    os._exit(0)


if __name__ == "__main__":
    main()
