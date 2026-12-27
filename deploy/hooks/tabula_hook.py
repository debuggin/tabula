"""The hook of Claude Code that shows an agent the memories in tabula that it needs now.

It shows what the agent does not have in view, and says nothing when there is nothing:
- after a compaction: what was ruled since the compaction before, and the memories the agent had looked up most often,
  each as it holds today;
- at a message, and before an act that changes something: the three rulings nearest to it that it has not read since.

What the agent has in view it takes from the transcript, so it keeps nothing itself. Where tabula is, it takes from the
settings of Claude Code, where it stands anyway. Whatever goes wrong, the agent works on: the hook says so in one line, once,
and writes the cause to tabula_hook.log in the settings folder.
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
# So many rulings at a message or an act, the nearest first, however near: a least likeness kept the right one out more
# often than a wrong one, and a wall of text is read by nobody.
LINES = 3
# A text is asked about as a whole and by its sentences, each of which may touch another ruling: at most so many of them, none
# shorter than this, and so many answers to each, since some of them were read already.
SENTENCES, SHORTEST, ANSWERS = 30, 25, 40
# Tabula takes no longer memory; what is longer is no answer of its.
LONGEST = 720
# After a compaction so much of each memory from its start, so that all find room.
EXCERPT = 100
# Claude Code puts a text of more than 10,000 characters into a file and shows only its beginning.
MOST = 9000
# Of what was looked up most often at most so many; the room is mostly used up before.
OFTEN = 60

MEMORY = re.compile(r"\bt-[2-9b-df-hjkmnp-tv-z]{5}\b")
FOUND = re.compile(r"^(t-\w{5}) (-?\d\.\d\d) \S+ \| (.*)$", re.M)
# The commands of a shell that change something for good.
CHANGES = re.compile(
    r"\bgit\b[^|;&\n]*\s(merge|rebase|cherry-pick|commit|push|revert|reset|clean|worktree (add|remove)|branch -[dD])\b"
    r"|(^|[;&|\n]\s*)(rm|rmdir|del|Remove-Item)\s|\bdocker\b[^|;&\n]*\s(rm|rmi|prune)\b|\btaskkill\b|\bStop-Process\b"
)
BOUNDARY = b'"subtype":"compact_boundary"'


class Failed(Exception):
    """Tabula can't be used, with the cause."""


class Refused(Failed):
    """Tabula works and says no to this call."""


# Tabula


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
    raise Failed("it is not in the settings of Claude Code")


def read_json(path):
    try:
        with open(path, encoding="utf-8") as file:
            return json.load(file)
    except FileNotFoundError:
        return {}


class Tabula:
    def __init__(self, event, until):
        self.until = until
        entry = settings_of("tabula", event.get("cwd") or ".")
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
            result = json.loads(body)["result"]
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
    path = event.get("transcript_path") or ""
    if event.get("agent_id"):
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


def excerpt(text, length=EXCERPT):
    text = " ".join(text.split())
    return text if len(text) <= length else text[:length].rstrip() + "..."


# The moments


def near(tabula, text, view):
    """The rulings nearest to this text or to one of its sentences that the agent has not read since the last compaction."""
    whole = " ".join(text.split())
    if not whole:
        return []
    parts = (" ".join(part.split()) for part in re.split(r"(?<=[.!?;])\s+|\n+", text))
    sentences = [part for part in parts if len(part) >= SHORTEST][:SENTENCES]
    answer = tabula.call("recall", questions=list(dict.fromkeys([whole, *sentences])), limit=ANSWERS)
    likeness, texts = {}, {}
    for memory, like, first in FOUND.findall(answer):
        likeness[memory] = max(float(like), likeness.get(memory, -1.0))
        # Its text stands at the first question that found it; the others only point there.
        texts.setdefault(memory, first)
    nearest = sorted(likeness, key=lambda memory: -likeness[memory])
    unread = (memory for memory in nearest if not in_view(texts[memory], view))
    return [f"{memory} | {excerpt(texts[memory], LONGEST)}" for memory in itertools.islice(unread, LINES)]


def rulings_on(event, text, view):
    return say(view, [("Rulings on this, in tabula:", ask(event, lambda tabula: near(tabula, text, view)))])


def at_message(event):
    view = since_compaction(transcript_of(event))
    text = event.get("prompt") or ""
    # A notice has its content in these two; the rest is paths and numbers.
    parts = re.findall(r"<(summary|result)>(.*?)</\1>", text, re.S) if "<task-notification>" in text else []
    text = " ".join(part for _, part in parts) or re.sub(r"<[^>\n]{1,80}>", " ", text)
    return rulings_on(event, text, view)


def act_of(event):
    """What the act is about, in its own words; nothing when it changes nothing."""
    tool, given = event.get("tool_name"), event.get("tool_input") or {}
    if tool == "Bash":
        command = str(given.get("command") or "")
        change = CHANGES.search(command)
        if not change:
            return ""
        return command[max(0, change.start()) :]
    if tool == "AskUserQuestion":
        return " ".join(str(one.get("question")) for one in given.get("questions") or [])
    return " ".join(str(given[key]) for key in ("description", "summary", "message", "prompt") if given.get(key))


def before_act(event):
    about = act_of(event)
    return rulings_on(event, about, since_compaction(transcript_of(event))) if about else ""


def text_of(content):
    """The text of an answer, which is one text or a list of parts."""
    if isinstance(content, list):
        return "\n".join(str(part.get("text")) for part in content if isinstance(part, dict))
    return str(content)


def dealt_with(stretch):
    """The memories this conversation saved or changed, the last first, and those it looked up, the most often found first."""
    calls, saved, found = {}, [], {}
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
            tool, ids = calls.get(part.get("tool_use_id")), MEMORY.findall(text_of(part.get("content")))
            if tool in ("remember", "change"):
                saved += ids[:1]
            if tool in ("recall", "read"):
                for memory in set(ids):
                    found[memory] = found.get(memory, 0) + 1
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
    if b'"type":"assistant"' not in stretch:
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
    text = say(b"", parts, most=sys.maxsize)
    start = "What holds now, from tabula and not from the summary; read shows one whole."
    return text and f"{start}\n{text}"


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
    folder = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")
    try:
        with open(os.path.join(folder, "tabula_hook.log"), "a", encoding="utf-8") as file:
            file.write(f"{time.strftime('%Y-%m-%dT%H:%M:%S%z')} {' '.join(cause.split())}\n")
    except OSError:
        pass


MOMENTS = {
    "SessionStart": after_compaction,
    "UserPromptSubmit": at_message,
    "PreToolUse": before_act,
}


def main():
    name = ""
    try:
        event = json.loads(sys.stdin.buffer.read().decode("utf-8", "replace"))
        name = event["hook_event_name"]
        text = MOMENTS[name](event)
    except Exception as e:
        text = f"The hook of tabula failed: {e!r}. So nothing of it is shown here; ask it yourself."
        note(text)
    if text and name:
        answer = {"hookSpecificOutput": {"hookEventName": name, "additionalContext": text}}
        # A lone half of a sign can't be written as UTF-8; as JSON's own escape it can.
        sys.stdout.write(json.dumps(answer))
        sys.stdout.flush()
    # What tabula still owes is not waited for.
    os._exit(0)


if __name__ == "__main__":
    main()
