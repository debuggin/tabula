"""Puts an MCP server and its hooks into every agent of this machine, or takes them out again.

  python agents.py show|put|out|ask FOLDER NAME URL TOKEN TOOL ARGUMENTS [REPLACED]

show says what put would change; put changes it and then asks; out takes all that is of NAME out; ask makes each agent
call TOOL, one that only reads, with ARGUMENTS (JSON). FOLDER has hooks.json, with the hooks that go
into the settings of each agent; below "Earlier programs" it names the programs that hooks of an older version started,
and those hooks go with their programs. "Without Claude Code" is what to say when Claude Code isn't there and others get
hooks. TOKEN is a file with the token that every agent gets. It goes into the agent's own settings, so that nothing has
to be set in the environment, which is done in another way on every system. REPLACED is a server whose entries go.

It knows no server by itself, so any server that is reached over HTTP is put in with the same file. Each entry is cut
into the text of its file or out of it, and before anything is written both texts are read and compared: all but the
entry has to be the same. The file as it was before the first change is kept beside it until out. Others that are put in
with this file keep such copies too, and what changes in the file changes in theirs, so that no token outlives its server.
"""

import difflib
import glob
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path
from urllib.parse import quote

HOME = Path.home()
JSON = json.JSONDecoder()
SPACE = re.compile(r"\s*")


class Wrong(Exception):
    pass


# What is said

SECRETS = set()
# The settings below these names go to a server or a program with the request or at its start, and are nobody's to read.
UNSEEN = ("headers", "http_headers", "env")
# Elsewhere the name tells, unless it names a variable that holds the secret.
SECRET_NAME = re.compile(r"(?i)(token|secret|passw|api.?key|credential)(?!.*env)")
PLACEHOLDER = re.compile(r"\$\{[^{}]*\}")


def keep_secret(value):
    """From now on it is said nowhere, in none of the forms in which a file or an address has it."""
    forms = (
        value,
        json.dumps(value)[1:-1],
        json.dumps(value, ensure_ascii=False)[1:-1],
        quote(value),
        quote(value, ""),
    )
    SECRETS.update(form for form in forms if form)


def hide(text):
    """Before a text is cut, too: half a token would not be known again."""
    for secret in sorted(SECRETS, key=len, reverse=True):
        # A short one may also be a part of a word.
        found = re.escape(secret) if len(secret) > 7 else rf"(?<!\w){re.escape(secret)}(?!\w)"
        text = re.sub(found, "<token>", text)
    return re.sub(r"Bearer (?!\$\{|<token>)[^\"'\s]+", "Bearer <token>", text)


def say(text, file=None):
    """The one place that prints, so whatever comes, a file, an answer or an error, no token goes past it."""
    print(hide(text), file=file, flush=True)


def seen(value, below=""):
    """The settings without what is nobody's to read. A placeholder is no secret."""
    if isinstance(value, dict):
        return {key: seen(one, below if below in UNSEEN else key) for key, one in value.items()}
    if isinstance(value, list):
        return [seen(one, below) for one in value]
    if not isinstance(value, str):
        return value
    if below in UNSEEN or SECRET_NAME.search(below):
        bearer = "Bearer " if value.startswith("Bearer ") else ""
        return (
            value
            if PLACEHOLDER.fullmatch(value.removeprefix(bearer))
            else f"{bearer}<{'token' if bearer else 'hidden'}>"
        )
    if "://" in value:
        value = re.sub(r"(//)[^/@\s]+@", r"\1<hidden>@", value)
        value = re.sub(r"([?&][^=&\s]+=)[^&\s]+", r"\1<hidden>", value)
    return value


def unseen(there, shown):
    """Each text of the settings that is not shown as it stands there, with what is shown."""
    if isinstance(there, str):
        if there != shown:
            yield there, shown
    elif isinstance(there, (dict, list)):
        for key in there if isinstance(there, dict) else range(len(there)):
            yield from unseen(there[key], shown[key])


# JSON, as text


def after_space(text, at):
    return SPACE.match(text, at).end()


def items(text, at):
    """The items of the object or list that begins at `at`: of each its key, where it begins, its value and its end."""
    found, place = [], after_space(text, at + 1)
    while text[place] not in "}]":
        start = place
        key = len(found)
        if text[at] == "{":
            key, place = JSON.raw_decode(text, place)
            place = after_space(text, after_space(text, place) + 1)
        end = JSON.raw_decode(text, place)[1]
        found.append((key, start, place, end))
        place = after_space(text, end)
        if text[place] == ",":
            place = after_space(text, place + 1)
    return found, place


def put_in(text, at, path, value, depth=1):
    """Puts the value at the path below the object or list that begins at `at`. The step None adds to a list."""
    there, close = items(text, at)
    step, rest = path[0], path[1:]
    for key, _, begin, end in there:
        if key == step and rest:
            return put_in(text, begin, rest, value, depth + 1)
        if key == step:
            return text[:begin] + written(text, value, depth) + text[end:]
    for inner in reversed(rest):
        value = [value] if inner is None else {inner: value}
    new = ("" if step is None else json.dumps(step) + ": ") + written(text, value, depth)
    line, unit = line_end(text), indent(text)
    if there:
        last = there[-1][3]
        return text[:last] + "," + line + unit * depth + new + text[last:]
    return text[: at + 1] + line + unit * depth + new + line + unit * (depth - 1) + text[close:]


def take_out(text, at, path):
    """Takes out what is at the path, and what holds it when nothing else is in there."""
    there, close = items(text, at)
    number = next(n for n, item in enumerate(there) if item[0] == path[0])
    _, start, begin, end = there[number]
    if path[1:]:
        shorter = take_out(text, begin, path[1:])
        if items(shorter, begin)[0]:
            return shorter
    if number:
        return text[: there[number - 1][3]] + text[end:]
    if len(there) > 1:
        return text[:start] + text[there[1][1] :]
    return text[: at + 1] + text[close:]


def written(text, value, depth):
    lines = json.dumps(value, indent=indent(text), ensure_ascii=False).split("\n")
    return (line_end(text) + indent(text) * depth).join(lines)


def indent(text):
    found = re.search(r'\n([ \t]+)"', text)
    return found[1] if found else "  "


def line_end(text):
    return "\r\n" if "\r\n" in text else "\n"


# The entries: of each kind of file what a server has in it, how that is put in, and how it is taken out


class Servers:
    """The object mcpServers, which Claude Code and Antigravity have."""

    read = staticmethod(json.loads)
    empty = "{}"

    def __init__(self, entry=None):
        self.entry = entry

    def take(self, text, name):
        if name in self.read(text).get("mcpServers", {}):
            text = take_out(text, text.index("{"), ["mcpServers", name])
        return text

    def put(self, text, name):
        if self.read(text).get("mcpServers", {}).get(name) == self.entry:
            return text
        return put_in(text, text.index("{"), ["mcpServers", name], self.entry)


class Named:
    """The hooks of Antigravity: an object with the hooks of each name."""

    read = staticmethod(json.loads)
    empty = "{}"

    def __init__(self, hooks):
        self.hooks = hooks

    def take(self, text, name):
        return take_out(text, text.index("{"), [name]) if name in self.read(text) else text

    def put(self, text, name):
        entry = self.hooks(name)
        return text if self.read(text).get(name) == entry else put_in(text, text.index("{"), [name], entry)


class Hooks:
    """The hooks of Claude Code and Codex: for each event a list, in which everybody's stand side by side."""

    read = staticmethod(json.loads)
    empty = "{}"

    def __init__(self, hooks, earlier=()):
        self.hooks, self.earlier = hooks, earlier

    @staticmethod
    def sign(entry):
        """By what an entry is known again when its address or its token has changed."""
        does = []
        for one in entry.get("hooks", []):
            # Of a command its program file: the first word that is no option of the interpreter.
            words = [word for word in one.get("args", []) if not word.startswith("-")]
            # A hook of somebody else may be of a type that has neither.
            what = one.get("url") or (words[0] if words else one.get("command", ""))
            does.append((one.get("type"), re.split(r"[/\\]", what)[-1]))
        return entry.get("matcher"), does

    def outdated(self, event, entry, name):
        """Whether all that it does is to start our programs, of today or of an older version, at a moment at which
        today's hooks don't."""
        does = self.sign(entry)[1]
        today = [(at, self.sign(one)) for at, one in self.each(name)]
        ours = [program for _, (_, all_of_it) in today for kind, program in all_of_it if kind == "command"]
        started = bool(does) and all(program in (*self.earlier, *ours) for _, program in does)
        return started and (event, self.sign(entry)) not in today

    def take_outdated(self, text, name):
        for event, entries in self.read(text).get("hooks", {}).items():
            # The last first, so that the numbers of the others stay.
            for number in reversed(range(len(entries))):
                if self.outdated(event, entries[number], name):
                    text = take_out(text, text.index("{"), ["hooks", event, number])
        return text

    def at(self, text, event, entry):
        there = self.read(text).get("hooks", {}).get(event, [])
        return next(((n, one) for n, one in enumerate(there) if self.sign(one) == self.sign(entry)), (None, None))

    def each(self, name):
        return [(event, entry) for event, entries in self.hooks(name).items() for entry in entries]

    def take(self, text, name):
        for event, entry in self.each(name):
            number, _ = self.at(text, event, entry)
            if number is not None:
                text = take_out(text, text.index("{"), ["hooks", event, number])
        return self.take_outdated(text, name)

    def put(self, text, name):
        text = self.take_outdated(text, name)
        for event, entry in self.each(name):
            number, there = self.at(text, event, entry)
            if there != entry:
                text = put_in(text, text.index("{"), ["hooks", event, number], entry)
        return text


class Whole:
    """A file of its own: a program that a hook starts."""

    read = staticmethod(str)
    empty = ""

    def __init__(self, text):
        self.text = text

    def take(self, text, name):
        return ""

    def put(self, text, name):
        return self.text


class Codex:
    """The table of the server, and the line that has Codex show its tools from the start."""

    read = staticmethod(tomllib.loads)
    empty = ""
    SHOWN = ("features", "code_mode", "direct_only_tool_namespaces")

    def __init__(self, url, headers):
        self.entry = {"url": url, "http_headers": headers}

    def shown(self, text):
        table = self.read(text)
        for step in self.SHOWN:
            table = table.get(step, {})
        return list(table)

    @staticmethod
    def table(lines, name):
        """From which line to which a table goes with those below it, without what is said above the next one."""
        head = re.compile(r"\s*\[\s*" + r"\s*\.\s*".join(f'"?{re.escape(step)}"?' for step in name) + r"\s*[\].]")
        start = next((n for n, line in enumerate(lines) if head.match(line)), None)
        if start is None:
            return None
        end = start + 1
        while end < len(lines) and (not lines[end].lstrip().startswith("[") or head.match(lines[end])):
            end += 1
        while end < len(lines) and re.match(r"\s*(#|$)", lines[end - 1]):
            end -= 1
        return start, end

    def cut(self, text, name):
        lines = text.splitlines(keepends=True)
        found = self.table(lines, name)
        if not found:
            return text
        start, end = found
        if start and not lines[start - 1].strip():
            start -= 1
        return "".join(lines[:start] + lines[end:])

    @staticmethod
    def add(text, *lines):
        line = line_end(text)
        return text + (line if text else "") + line.join(lines) + line

    def take(self, text, name):
        if name in self.read(text).get("mcp_servers", {}):
            text = self.cut(text, ("mcp_servers", name))
        shown = f"mcp__{name}"
        if shown in self.shown(text):
            if self.shown(text) == [shown]:
                text = self.cut(text, self.SHOWN[:2])
            else:
                text = self.in_list(
                    text, lambda inside: re.sub(rf',\s*"{shown}"|"{shown}"\s*,\s*', "", inside, count=1)
                )
        return text

    def in_list(self, text, change):
        return re.sub(
            rf"(?m)^([ \t]*{self.SHOWN[-1]}\s*=\s*\[)([^\]]*)\]", lambda m: m[1] + change(m[2]) + "]", text, count=1
        )

    def put(self, text, name):
        if self.read(text).get("mcp_servers", {}).get(name) != self.entry:
            headers = ", ".join(f"{key} = {json.dumps(value)}" for key, value in self.entry["http_headers"].items())
            url = json.dumps(self.entry["url"])
            new = [f"[mcp_servers.{name}]", f"url = {url}", f"http_headers = {{ {headers} }}"]
            lines = text.splitlines(keepends=True)
            if found := self.table(lines, ("mcp_servers", name)):
                lines[slice(*found)] = [line + line_end(text) for line in new]
                text = "".join(lines)
            else:
                text = self.add(text, *new)
        shown = f"mcp__{name}"
        mode = self.read(text).get("features", {}).get("code_mode")
        if shown in self.shown(text):
            return text
        if mode is None:
            return self.add(text, f"[{'.'.join(self.SHOWN[:2])}]", f'{self.SHOWN[-1]} = ["{shown}"]')
        if not self.shown(text):
            raise Wrong(f"{'.'.join(self.SHOWN[:2])} is there without {self.SHOWN[-1]}")
        return self.in_list(text, lambda inside: re.sub(r'(?<=")(?=[^"]*$)', f', "{shown}"', inside))


def without(kind, text, names):
    """What the file says beside the entries of these servers."""
    said = kind.read(text)

    def clean(table, *path):
        inner = table.get(path[0])
        if inner and path[1:]:
            clean(inner, *path[1:])
        if not inner:
            table.pop(path[0], None)

    if isinstance(kind, Whole):
        return None
    if isinstance(kind, Named):
        return {name: hooks for name, hooks in said.items() if name not in names}
    if isinstance(kind, Hooks):
        ours = [(event, kind.sign(entry)) for name in names for event, entry in kind.each(name)]
        for event, there in list(said.get("hooks", {}).items()):
            there[:] = [one for one in there if (event, kind.sign(one)) not in ours and not kind.outdated(event, one, names[0])]
            clean(said, "hooks", event)
        return said
    servers = "mcp_servers" if isinstance(kind, Codex) else "mcpServers"
    for name in names:
        said.get(servers, {}).pop(name, None)
    clean(said, servers)
    if isinstance(kind, Codex):
        mode = said.get("features", {}).get("code_mode", {})
        if kind.SHOWN[-1] in mode:
            mode[kind.SHOWN[-1]] = [one for one in kind.shown(text) if one.removeprefix("mcp__") not in names]
        clean(said, *kind.SHOWN)
    return said


# The agents


class Agent:
    def __init__(self, name, program, files, call):
        self.name, self.program, self.files, self.call = name, program, files, call


def read(file, kind):
    """What a settings file says. Claude Code passes over one it cannot read, and `claude -p` says nothing of it."""
    try:
        said = kind.read(file.read_text("utf-8"))
    except ValueError as e:
        raise Wrong(f"{file} cannot be read: {e}") from e
    if not isinstance(kind, Whole):
        # An agent may tell of its settings in an answer.
        for there, _ in unseen(said, seen(said)):
            if len(there) > 7:
                keep_secret(there.removeprefix("Bearer "))
    return said


def accounts():
    """The settings folders of Claude Code that somebody has set up, each with its state file."""
    for folder in sorted(HOME.glob(".claude*")):
        state = HOME / ".claude.json" if folder.name == ".claude" else folder / ".claude.json"
        if folder.is_dir() and state.is_file():
            if read(state, Servers).get("hasCompletedOnboarding"):
                yield folder, state
            else:
                say(f"{folder}: not set up by anybody, left as it is")


def agents(server, replaced):
    """Those on this machine, and with Claude Code the projects that name the replaced server themselves."""

    def hooks(agent, kind, file):
        if not server.hooks(agent, server.name, file.parent):
            return []
        # The programs first: a hook whose program is missing would fail at each event. One that no hook starts any more
        # is put in without a line, so it goes.
        programs = [(file.parent / "hooks" / name, Whole(text)) for name, text in server.programs(agent)]
        earlier = [(file.parent / "hooks" / name, Whole("")) for name in server.earlier]
        more = [server.earlier] if kind is Hooks else []
        return [*programs, (file, kind(lambda name: server.hooks(agent, name, file.parent), *more)), *earlier]

    def headers(token):
        return {"Authorization": f"Bearer {token}"}

    if program := shutil.which("claude"):
        entry = {"type": "http", "url": server.url, "headers": headers(server.token)}
        projects = {}
        for folder, state in accounts():
            files = [(state, Servers(entry)), *hooks("Claude Code", Hooks, folder / "settings.json")]
            yield Agent(
                f"Claude Code ({folder.name})", program, files, lambda program, ask, f=folder: claude(program, f, ask)
            )
            for project in read(state, Servers).get("projects", {}) if replaced else []:
                file = Path(project) / ".mcp.json"
                if file.is_file():
                    projects[os.path.normcase(file.resolve())] = file.resolve()
        for file in projects.values():
            yield Agent(f"Claude Code in {file.parent}", None, [(file, Servers())], None)
    else:
        say("Claude Code: not on this machine")
    if program := shutil.which("codex"):
        folder = HOME / ".codex"
        files = [(folder / "config.toml", Codex(server.url, headers(server.token)))]
        files += hooks("Codex", Hooks, folder / "hooks.json")
        if server.hooks("Codex", server.name, folder):
            say("Codex: runs a new or changed hook only after you have looked at it there with /hooks")
        yield Agent("Codex", program, files, lambda program, ask: codex(program, folder, ask))
    else:
        say("Codex: not on this machine")
    if program := shutil.which("agy"):
        config = HOME / ".gemini" / "config"
        files = [(config / "mcp_config.json", Servers({"serverUrl": server.url, "headers": headers(server.token)}))]
        files += hooks("Antigravity", Named, config / "hooks.json")
        yield Agent("Antigravity", program, files, antigravity)
    else:
        say("Antigravity: not on this machine")


# Asking each for a real call: what its own record says of it, never what the model says


def run(command, **more):
    kept = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "ANTHROPIC_"))}
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        try:
            done = subprocess.run(
                command, cwd=folder, env=kept | more, stdin=subprocess.DEVNULL, capture_output=True, timeout=300,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )  # fmt: skip
        except subprocess.TimeoutExpired:
            raise Wrong("no end after 300 seconds") from None
    said = done.stdout.decode("utf-8", "replace").strip()
    lines = [json.loads(line) for line in said.splitlines() if line.startswith("{") and line.endswith("}")]
    return lines, hide(done.stderr.decode("utf-8", "replace").strip() or said)[-400:]


def words(content):
    if isinstance(content, str):
        return content
    return " ".join(part.get("text", "") for part in content or [] if isinstance(part, dict))


def claude(program, folder, ask):
    more = {} if folder.name == ".claude" else {"CLAUDE_CONFIG_DIR": str(folder)}
    command = [program, "-p", ask.prompt, "--model", "haiku", "--allowedTools", f"mcp__{ask.name}__{ask.tool}"]
    command += ["--output-format", "stream-json", "--verbose", "--include-hook-events", "--no-session-persistence"]
    lines, end = run(command, **more)
    calls, hooked = set(), None
    for line in lines:
        if line.get("subtype") == "hook_response" and line.get("hook_event") == "PreToolUse":
            hooked = line.get("outcome")
        content = line.get("message", {}).get("content") if line.get("type") in ("assistant", "user") else None
        for part in content if isinstance(content, list) else []:
            if part.get("type") == "tool_use" and part["name"] == f"mcp__{ask.name}__{ask.tool}":
                calls.add(part["id"])
            if part.get("type") == "tool_result" and part["tool_use_id"] in calls:
                if part.get("is_error"):
                    raise Wrong(words(part["content"]))
                if hooked != "success" and "PreToolUse" in ask.wanted.get("Claude Code", {}):
                    raise Wrong(f"the call was answered, but the hook before it was not: {hooked}")
                return words(part["content"])
    raise Wrong(f"it did not call; its last words: {end}")


def codex(program, folder, ask):
    lines, end = run(
        [program, "exec", "--json", "--ephemeral", "--skip-git-repo-check", ask.prompt], CODEX_HOME=str(folder)
    )
    for line in lines:
        item = line.get("item", {})
        if line.get("type") == "item.completed" and item.get("type") == "mcp_tool_call" and item["server"] == ask.name:
            result = item.get("result") or {}
            if item.get("error") or item.get("status") != "completed":
                raise Wrong(str(item.get("error") or words(result.get("content"))))
            return words(result.get("content"))
    raise Wrong(f"it did not call; its last words: {end}")


def antigravity(program, ask):
    lines, end = run([program, "-p", ask.prompt, "--print-timeout", "4m", "--output-format", "json"])
    if not lines or not lines[0].get("conversation_id"):
        raise Wrong(end)
    record = HOME / ".gemini/antigravity-cli/brain" / lines[0]["conversation_id"]
    record = (record / ".system_generated/logs/transcript_full.jsonl").read_text("utf-8")
    steps = [json.loads(line) for line in record.splitlines()]
    for at, step in enumerate(steps):
        for number, called in enumerate(step.get("tool_calls") or [], at + 1):
            to = called["args"]
            if called["name"] == f"mcp_{ask.name}_{ask.tool}" or (to.get("ServerName"), to.get("ToolName")) == (
                ask.name,
                ask.tool,
            ):
                answer = steps[number]
                said = re.sub(r"^(\w+ At: .*\n)*", "", answer.get("content", ""))
                if answer["status"] != "DONE":
                    raise Wrong(said)
                return said
    raise Wrong(f"it did not call; its last words: {hide(lines[0].get('response', ''))[-400:]}")


class Server:
    def __init__(self, folder, name, url, token, tool, arguments):
        self.name, self.url, self.tool = name, url, tool
        self.token = Path(token).read_text("utf-8").strip()
        keep_secret(self.token)
        self.folder = Path(folder)
        self.wanted = json.loads((self.folder / "hooks.json").read_text("utf-8"))
        self.earlier = self.wanted.pop("Earlier programs", [])
        self.alone = self.wanted.pop("Without Claude Code", "")
        self.prompt = (
            f"Call the tool {tool} of the MCP server {name} once, with exactly these arguments: {arguments} "
            "Call nothing else, and end with the first line of its answer."
        )

    def hooks(self, agent, name, folder):
        """The hooks there are for this agent, with what differs filled in; {hooks} is where their programs lie,
        and ${NAME} a variable that the install is given."""
        filled = {"name": name, "server": self.url.removesuffix("/mcp"), "token": self.token}
        filled |= {"hooks": (folder / "hooks").as_posix(), "python": "python" if os.name == "nt" else "python3"}

        def value(found):
            needed, word = found.groups()
            if needed is None:
                return filled.get(word, found[0])
            if needed not in os.environ:
                raise Wrong(f"{self.folder / 'hooks.json'} needs {needed}, and it is not set")
            return os.environ[needed]

        def fill(there):
            if isinstance(there, dict):
                return {key: fill(one) for key, one in there.items()}
            if isinstance(there, list):
                return [fill(one) for one in there]
            return re.sub(r"\$\{(\w+)\}|\{(\w+)\}", value, there) if isinstance(there, str) else there

        return fill(self.wanted.get(agent, {}))

    def programs(self, agent):
        """The programs these hooks start, each with its text."""
        for name in dict.fromkeys(re.findall(r"\{hooks\}/([\w.]+)", json.dumps(self.wanted.get(agent, {})))):
            yield name, (self.folder / "hooks" / name).read_text("utf-8")


def lines_of(kind, text):
    """What of a file may be shown, line by line. JSON is laid out anew: a file may be a single line, with all that others
    keep in it, and a line that only gets a comma is not changed."""
    said = kind.read(text or kind.empty)
    if not isinstance(kind, Codex):
        return [line.rstrip(",") for line in json.dumps(seen(said), indent=2, ensure_ascii=False).splitlines()]

    for there, shown in unseen(said, seen(said)):
        for form in (json.dumps(there), json.dumps(there, ensure_ascii=False), f"'{there}'"):
            text = text.replace(form, json.dumps(shown))
    return text.splitlines()


def show(path, kind, old, new):
    if isinstance(kind, Whole):
        # Nobody reads a program here; it lies beside this one.
        what = "goes" if not new else "changed" if old else "new"
        say(f"{path}: a program of {len((new or old).splitlines())} lines, {what}")
        return
    say(f"{path}:")
    lines = list(difflib.unified_diff(lines_of(kind, old), lines_of(kind, new), n=0, lineterm=""))[2:]
    if not lines:
        say("  only a token changes, or how the file is laid out")
    for line in lines:
        say("  ..." if line.startswith("@@") else f"  {line}")


def write(path, text, server, mode_of=None):
    """In one step, so that nobody ever reads half a file."""
    path.parent.mkdir(parents=True, exist_ok=True)
    fresh = path.with_name(f"{path.name}.new-{server.name}")
    fresh.write_bytes(text.encode("utf-8"))
    if mode_of:
        shutil.copymode(mode_of, fresh)
    if server.token in text:
        fresh.chmod(0o600)
    os.replace(fresh, path)


def change(act, path, kind, server, replaced):
    """Says what changes in the file, and changes it unless it is only to be shown. False when nothing does."""
    path = Path(os.path.realpath(path))
    there = path.is_file()
    old = path.read_bytes().decode("utf-8") if there else kind.empty
    names = [name for name in (server.name, replaced) if name]
    # In a project's own file nothing is put.
    in_project = isinstance(kind, Servers) and not kind.entry

    def changed(old, put):
        new = old
        for name in names:
            if name == replaced or (act == "out" and not in_project):
                new = kind.take(new, name)
        if put:
            new = kind.put(new, server.name)
        if without(kind, old, names) != without(kind, new, names):
            raise Wrong("more than the entry would change")
        return new

    kept = path.with_name(f"{path.name}.before-{server.name}")
    if in_project:
        # A project's file may hold a token, so the copy of it does not stay in the project.
        kept = HOME / ".claude" / (re.sub(r"\W", "-", str(path.parent)) + kept.name)
    others = {}
    at = path
    try:
        new = changed(old, act != "out" and not in_project)
        if not in_project and not isinstance(kind, Whole):
            for at in sorted(path.parent.glob(glob.escape(path.name) + ".before-*")):
                if at != kept:
                    said = at.read_bytes().decode("utf-8")
                    # What came after that copy was made is not put into it.
                    others[at] = said, changed(said, act != "out" and kind.take(said, server.name) != said)
    except (ValueError, LookupError, AttributeError, TypeError, StopIteration, Wrong) as e:
        raise Wrong(f"{at}: left as it is, its form is not one that is known here: {e!r}") from e
    if new != old:
        show(path, kind, old, new)
    if act == "show":
        return new != old
    # Without a copy of its own the file was made here.
    made_here = not kept.exists()
    if new != old and there and made_here and act == "put" and not isinstance(kind, Whole):
        shutil.copy2(path, kept)
    if new != old and new == kind.empty and (made_here or in_project):
        path.unlink()
        if isinstance(kind, Whole):
            for folder in path.parents:
                if folder.name.startswith(".claude") or any(folder.iterdir()):
                    break
                folder.rmdir()
    elif new != old:
        write(path, new, server, path if there else None)
    for copy, (said, now) in others.items():
        if now == said:
            continue
        if now == kind.empty and act == "out" and made_here:
            # There was no file before the one that was made here, so whoever comes last takes the file away.
            copy.unlink()
        else:
            write(copy, now, server, copy)
    if act == "out" and not in_project and kept.exists():
        kept.unlink()
        say(f"{kept}: the copy goes")
    return new != old or act == "out" and not made_here


def main():
    act, *given = sys.argv[1:]
    if act not in ("show", "put", "out", "ask"):
        raise Wrong(f"show, put, out or ask, not {act}")
    server, replaced = Server(*given[:6]), "".join(given[6:])
    found = list(agents(server, replaced))
    if act in ("show", "put") and found and server.alone and not shutil.which("claude"):
        say(server.alone)
    if act != "ask":
        files = [file for agent in found for file in agent.files]
        if act == "out":
            # A hook goes before its program.
            files.sort(key=lambda file: isinstance(file[1], Whole))
        changed = [change(act, *file, server, replaced) for file in files]
        if act == "out":
            # Those of the projects' own files, which only put knows.
            for copy in (HOME / ".claude").glob(f"*.mcp.json.before-{server.name}"):
                copy.unlink()
                say(f"{copy}: the copy goes")
                changed.append(True)
        if not any(changed):
            say("nothing to change")
        elif act == "show":
            say(f"{sum(changed)} file{'s' if sum(changed) > 1 else ''} would change; nothing was changed")
    if act in ("show", "out"):
        return 0
    silent = 0
    for agent in found:
        if agent.call:
            try:
                for file, kind in agent.files:
                    if file.is_file():
                        read(file, kind)
                answer = hide(agent.call(agent.program, server)).strip().splitlines()[0]
                say(f"{agent.name}: answered: {answer[:160]}")
            except Wrong as e:
                silent += 1
                say(f"{agent.name}: NOT answered: {e}")
    return 1 if silent else 0


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    try:
        sys.exit(main())
    except Wrong as e:
        say(f"agents: {e}", sys.stderr)
        sys.exit(1)
