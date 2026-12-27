"""Claude Code runs this in the background when a turn has ended (hook Stop, asyncRewake); Codex and Antigravity, named by
the last argument, have no such way and wait for it.

It takes what the user wrote since the turn before ended. Did they rule something, and was nothing saved,
it ends with 2 and Claude Code wakes the agent with the line it wrote. Otherwise it is silent.
Agents that no person writes to have no such words, so it does nothing for them.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time

SAVES = re.compile(r"mcp__.*tabula.*__(remember|change)$")
PROGRAM = sys.argv[-1] if sys.argv[-1] in ("codex", "antigravity") else "claude"
TURN_ENDED = ("stop_hook_summary", "turn_duration")
PASTED = re.compile(r"<pasted_content[\s\S]*?</pasted_content[^>]*>")
MODEL = "sonnet"
SECONDS = 40
QUESTION = """\
You read what the owner of a software project wrote to the agent who leads the work for them, one or several messages. Say whether the owner ruled something in any of them that an agent who starts next month has to know: how the product must be, how work is done, what is never done, which tool, name, place, account or value is used, or that something is dropped for good. Read every message, not only the last; one ruling in one of them is enough.

These are no rulings: a question that only wants to know; an order for right now ("land it", "restart it", "yes delete them"); a yes to a single act; anger or praise without a rule in it; news about the present state ("I reconnected it").
A yes to a proposal about how things will be from now on is a ruling; the agent's words before it show what was proposed.

Answer with one line: the owner's own words that are the ruling, copied exactly. When there is no ruling in any message, answer with the one word none.
"""


class NoAnswer(Exception):
    """The model could not be asked, or what came back is no answer."""


def words(text):
    return re.findall(r"\w+", text.lower())


def written(content):
    if isinstance(content, str):
        return content
    return "\n".join(part.get("text") or "" for part in content or [] if isinstance(part, dict) and part.get("type") == "text")


def records(path, prompt):
    """The transcript's last records, from the last end of a turn before this prompt; the file grows to hundreds of MB."""
    size = os.path.getsize(path)
    length = 1 << 20
    while True:
        with open(path, "rb") as file:
            file.seek(max(0, size - length))
            lines = file.read(length).split(b"\n")
        if length < size:
            lines = lines[1:]
        found, ended, here = [], None, None
        for line in lines:
            if not any(key in line for key in (b'"promptId"', b'"queued_command"', b'"type":"assistant"', b'"turn_duration"', b'"stop_hook_summary"')):
                continue
            try:
                record = json.loads(line)
            except ValueError:
                continue
            if not isinstance(record, dict) or record.get("isSidechain"):
                continue
            if here is None and record.get("promptId") == prompt:
                here = len(found)
            elif here is not None and record.get("promptId") not in (None, prompt):
                break
            if here is None and record.get("subtype") in TURN_ENDED:
                ended = len(found)
            found.append(record)
        if length >= size or (here is not None and ended is not None and any(r["type"] == "assistant" for r in found[:ended])):
            return ([], []) if here is None else (found[: ended or 0], found[ended or 0 :])
        length *= 4


def turn(path, prompt):
    """What the user wrote, each with what the agent had said before it, and whether something was really saved."""
    before, now = records(path, prompt)
    said, messages, seen, saves, saved = "", [], set(), set(), False
    for number, record in enumerate(before + now):
        if record["type"] == "assistant":
            for part in record["message"].get("content") or []:
                if part.get("type") == "text" and part["text"].strip():
                    said = part["text"]
                if number >= len(before) and part.get("type") == "tool_use" and SAVES.search(part["name"]):
                    saves.add(part["id"])
            continue
        if number < len(before):
            continue
        content = (record.get("message") or {}).get("content")
        for part in content if isinstance(content, list) else []:
            if part.get("type") == "tool_result" and part.get("tool_use_id") in saves and not part.get("is_error"):
                saved = True
        source = record.get("attachment") or record
        if (source.get("origin") or {}).get("kind") != "human" or record.get("isMeta"):
            continue
        name = source.get("source_uuid") or record.get("uuid")
        text = PASTED.sub("(pasted text)", written(source.get("prompt") if source is not record else content)).strip()
        if name in seen or not words(text.replace("(pasted text)", "")):
            continue
        seen.add(name)
        messages.append((said, text))
    return messages, saved


def typed(said, first):
    """Whether a person writes in this session of Codex or Antigravity, and no agent started it."""
    if PROGRAM == "codex":
        # Claude Code is named here when its plugin for Codex started the session.
        return first.get("originator") not in ("codex_exec", "Claude Code") and not isinstance(first.get("source"), dict)
    if said["rootConversationId"] != said["conversationId"]:
        return False
    # The command line keeps here what is typed into it, and nothing of agy -p. The app has no such file.
    typed_in = os.path.join(said["artifactDirectoryPath"], "..", "..", "history.jsonl")
    if not os.path.exists(typed_in):
        return True
    with open(typed_in, "rb") as file:
        return said["conversationId"].encode() in file.read()


def turn_elsewhere(said):
    """What turn gives, from a transcript of Codex or Antigravity."""
    import tabula_hook

    with open(tabula_hook.transcript_of(said), "rb") as file:
        rows = tabula_hook.rows_of(file.read())
    if not typed(said, rows[0].get("payload") or {}):
        return [], False
    before, messages, now, ended = "", [], [], False
    for row in rows:
        payload = row.get("payload") or {}
        item = payload.get("item") or {}
        kind = item.get("type") or payload.get("type") or row.get("type")
        if ended and kind in ("UserMessage", "USER_INPUT", "SYSTEM_MESSAGE"):
            messages, now, ended = [], [], False
        now.append(row)
        if kind == "UserMessage":
            messages.append((before, tabula_hook.text_of(item.get("content"))))
        if kind == "USER_INPUT" and (found := tabula_hook.WRITTEN.search(row.get("content") or "")):
            messages.append((before, found[1] or ""))
        if kind == "AgentMessage":
            before = tabula_hook.text_of(item.get("content"))
        if kind == "PLANNER_RESPONSE":
            before = row.get("content") or before
        ended = ended or kind == "task_complete" or kind == "PLANNER_RESPONSE" and not row.get("tool_calls")
    saved = any(tool in ("remember", "change") for tool, _ in tabula_hook.answered(now))
    return [(agent, text) for agent, text in messages if words(text)], saved


def ruling(messages):
    """The user's own words that are the ruling, or None."""
    asked = "\n\n".join((f"THE AGENT, BEFORE:\n{said[-600:]}\n\n" if said else "") + f"THE OWNER:\n{text}" for said, text in messages)
    command = ["claude", "-p", "--model", MODEL, "--setting-sources", "", "--strict-mcp-config", "--tools", "",
               "--no-session-persistence", "--output-format", "json", "--system-prompt", QUESTION.strip()]
    try:
        done = subprocess.run(command, input=asked.encode("utf-8", "replace"), capture_output=True, timeout=SECONDS, cwd=tempfile.gettempdir(),
                              creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    except subprocess.TimeoutExpired:
        raise NoAnswer(f"no answer within {SECONDS} seconds") from None
    except OSError as error:
        raise NoAnswer(f"claude did not start: {error}") from None
    try:
        reply = json.loads(done.stdout)
        answer = reply["result"]
        lines = [line.strip(" *\"") for line in answer.splitlines() if line.strip(" *\"")]
    except (ValueError, KeyError, TypeError, AttributeError):
        raise NoAnswer(f"claude ended with {done.returncode}: {(done.stderr or done.stdout).decode('utf-8', 'replace').strip()[:200]!r}") from None
    if reply.get("is_error") or not lines:
        raise NoAnswer(f"claude said {answer[:200]!r}")
    said, theirs = words(lines[-1]), words(" ".join(text for _, text in messages))
    if said and said != ["none"] and f" {' '.join(said)} " in f" {' '.join(theirs)} ":
        return lines[-1]
    if said[:1] == ["none"]:
        return None
    raise NoAnswer(f"the answer is not in the user's words: {answer[:200]!r}")


def short(text):
    text = " ".join(text.split())
    return text if len(text) <= 300 else text[:300] + " ..."


def main():
    messages, session = [], "?"
    try:
        said = json.loads(sys.stdin.buffer.read())
        session = said.get("session_id") or said.get("conversationId")
        if said.get("continuationActive") or PROGRAM == "codex" and said.get("stop_hook_active"):  # it has spoken already
            return 0
        if not os.path.exists(said.get("transcript_path") or said["transcriptPath"]):  # a session that keeps no transcript has no person at the keys
            return 0
        messages, saved = turn(said["transcript_path"], said["prompt_id"]) if PROGRAM == "claude" else turn_elsewhere(said)
        if not messages or saved:
            return 0
        found = ruling(messages)
        if found is None:
            return 0
        line = f'The user ruled this and nothing was saved: "{short(found)}". Save it in tabula if it lasts. What only holds for this session or for now is not saved: say so in one line.'
    except Exception as error:  # whatever goes wrong here, the agent works on as if there were no hook
        cause = " ".join((str(error) if isinstance(error, NoAnswer) else f"{type(error).__name__}: {error}").split())
        with open(os.path.splitext(os.path.abspath(__file__))[0] + ".log", "a", encoding="utf-8") as log:
            log.write(f"{time.strftime('%Y-%m-%dT%H:%M:%S')} {session} {cause}\n")
        if not messages:
            return 0
        theirs = short(" / ".join(text for _, text in messages))
        line = f'Whether the user ruled something could not be asked ({cause[:200]}). If this holds a ruling, save it in tabula: "{theirs}"'
    if PROGRAM == "antigravity":
        print(json.dumps({"decision": "continue", "reason": line}))
        return 0
    sys.stderr.buffer.write(line.encode("utf-8", "replace"))
    return 2


if __name__ == "__main__":
    sys.exit(main())
