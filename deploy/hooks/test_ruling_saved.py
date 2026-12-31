"""python test_ruling_saved.py: the hook as a process of its own on written transcripts, with a stand-in for claude that answers, is slow or breaks. All cases run at once."""
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import uuid
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
START = """
import subprocess, sys
sys.path.insert(0, sys.argv[1]); sys.argv = [sys.argv[1] + "/ruling_saved.py", *sys.argv[2:]]
import ruling_saved
run = subprocess.run
subprocess.run = lambda command, **more: run([sys.executable, "-c", sys.argv[1], *command[1:]], **more)
ruling_saved.shutil.which = lambda name: name
ruling_saved.SECONDS = 5
sys.exit(ruling_saved.main())
"""
SAY = "import json,sys; asked = sys.stdin.buffer.read().decode(); print(json.dumps({'is_error': False, 'result': %s}))"
RULE = "every file goes in the folder kiwi"
OTHER = "always print dates in blue"
MEMORY = "Use blue ink for dates."
YES, NO = SAY % repr(RULE), SAY % "'none'"
NEVER = "raise SystemExit('the model must not be asked')"


def compare(saved, *missing):
    answer = "\n".join(missing) or "none"
    return SAY % f"({answer!r} if json.loads(asked)['saved'] == {saved!r} else 'unexpected saves')"


def person(text, prompt="now", **more):
    return {"type": "user", "promptId": prompt, "uuid": str(uuid.uuid4()), "origin": {"kind": "human"}, "message": {"role": "user", "content": text}, **more}


def notice(text, prompt="now"):
    return person(text, prompt, origin={"kind": "task-notification"})


def meanwhile(text, kind="human"):
    return {"type": "attachment", "uuid": str(uuid.uuid4()), "attachment": {"type": "queued_command", "source_uuid": str(uuid.uuid4()), "prompt": [{"type": "text", "text": text}], "origin": {"kind": kind}}}


def agent(text="Done."):
    return {"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}


def call(name, refused=False, prompt="now", **given):
    key = str(uuid.uuid4())
    use = {"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": key, "name": name, "input": given}]}}
    result = {"type": "tool_result", "tool_use_id": key, "content": "nearby memory: " + RULE, **({"is_error": True} if refused else {})}
    return [use, {"type": "user", "promptId": prompt, "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": [result]}}]


END = {"type": "system", "subtype": "stop_hook_summary"}
OLD = [person("hello", "old"), agent("Hello."), END]
CONTINUED = [END, meanwhile("Stop hook feedback: " + RULE, "task-notification"), agent("Only for today.")]
WOKEN, SILENT, LOGGED = "woken", "silent", "logged"
# name: (records, stand-in for claude, what happens, words in the reminder or log)
CASES = {
    "a ruling not saved": ([*OLD, person(RULE), agent()], YES, WOKEN, RULE),
    "no ruling": ([*OLD, person("how far are we?"), agent()], NO, SILENT, ""),
    "permission for this job": ([*OLD, agent("Shall I replace the printer and try it?"), person("yes, do it"),
                                 meanwhile("tell me after lunch"), agent()],
                                SAY % "'none' if 'replace the printer' in asked and 'after lunch' in asked else 'yes, do it'", SILENT, ""),
    "none with a reason": ([*OLD, person("how far are we?"), agent()], SAY % "'It only asks.\\n\\nnone.'", SILENT, ""),
    "a quote explained away": ([*OLD, person("how far are we?"), agent()], SAY % "'how far are we?\\nIt only asks.\\nnone'", SILENT, ""),
    "a ruling that begins with none": ([*OLD, person("none of these go in kiwi"), agent()], SAY % "'none of these go in kiwi'", WOKEN, "none of these"),
    "two missing in one message": ([*OLD, person(RULE + ". " + OTHER), agent()], SAY % repr(RULE + "\n" + OTHER), WOKEN, (RULE, OTHER)),
    "a quote across lines": ([*OLD, person(RULE.replace(" goes", "\ngoes")), agent()],
                             SAY % "json.loads(asked)['messages'][0]['owner'].replace('\\n', r'\\n')", WOKEN, RULE),
    "quotes with commentary": ([*OLD, person(RULE), meanwhile(OTHER), agent()],
                               SAY % repr("Two decisions.\n\n" + RULE + "\n" + OTHER), WOKEN, (RULE, OTHER)),
    "one saved and one missing": ([*OLD, person(OTHER), *call("mcp__tabula__remember", text=MEMORY), meanwhile(RULE), agent()],
                                   compare([MEMORY], RULE), WOKEN, RULE),
    "one of two saves refused": ([*OLD, person(OTHER), meanwhile(RULE), *call("mcp__tabula__remember", text=MEMORY),
                                  *call("mcp__tabula__change", refused=True, old="All files.", new=RULE), agent()],
                                 compare([MEMORY], RULE), WOKEN, RULE),
    "all saved": ([*OLD, person(RULE), meanwhile(OTHER), *call("mcp__tabula__remember", text=RULE),
                   *call("mcp__tabula__change", old="Red ink.", new=MEMORY), agent()], compare([RULE, MEMORY]), SILENT, ""),
    "only the new passage": ([*OLD, person(RULE), *call("mcp__tabula__change", old=RULE, new=MEMORY, reason=RULE), agent()],
                              compare([MEMORY], RULE), WOKEN, RULE),
    "only the source changed": ([*OLD, person(RULE), *call("mcp__tabula__change", source=RULE), agent()], compare([], RULE), WOKEN, RULE),
    "tabula refused to save": ([*OLD, person(RULE), *call("mcp__tabula__remember", refused=True, text=RULE), agent()], compare([], RULE), WOKEN, RULE),
    "no result yet": ([*OLD, person(RULE), call("mcp__tabula__remember", text=RULE)[0], agent()], compare([], RULE), WOKEN, RULE),
    "only read": ([*OLD, person(RULE), *call("mcp__tabula__recall"), agent()], YES, WOKEN, RULE),
    "saved in the turn before": ([person("hello", "old"), *call("mcp__tabula__remember", prompt="old", text=RULE), END, person(RULE), agent()], compare([], RULE), WOKEN, RULE),
    "sent while the agent worked": ([*OLD, notice("a build ended"), agent(), meanwhile(RULE), agent()], YES, WOKEN, RULE),
    "in a turn that was broken off": ([*OLD, person(RULE, "broken"), agent(), person("go on"), agent()], YES, WOKEN, RULE),
    "judged at the end before": ([*OLD, person(RULE, "before"), agent(), END, notice("Stop hook feedback"), agent()], NEVER, SILENT, ""),
    "same prompt after answering the hook": ([*OLD, person(RULE), agent(), *CONTINUED], YES, SILENT, ""),
    "queued words already answered": ([*OLD, notice("a build ended"), meanwhile(RULE), agent(), *CONTINUED, END], YES, SILENT, ""),
    "new words during the continuation": ([*OLD, person(RULE), agent(), *CONTINUED, meanwhile("always use lime"), agent()],
                                          SAY % "'always use lime' if 'kiwi' not in asked else 'none'", WOKEN, "always use lime"),
    "the end of this turn is written already": ([*OLD, person(RULE), agent(), END], YES, WOKEN, RULE),
    "the next turn has begun": ([*OLD, person(RULE), agent(), END, person("other", "next"), *call("mcp__tabula__remember", prompt="next", text=RULE)],
                                compare([], RULE), WOKEN, RULE),
    "only a notice": ([*OLD, notice(RULE), agent()], NEVER, SILENT, ""),
    "another agent writes": ([*OLD, person(RULE, origin={"kind": "peer"}), meanwhile(RULE, "peer"), agent()], NEVER, SILENT, ""),
    "a worker without a person": ([{k: v for k, v in person(RULE).items() if k != "origin"}, agent()], NEVER, SILENT, ""),
    "a subagent in the same file": ([*OLD, person("go"), {**person(RULE), "isSidechain": True}, agent()], SAY % "'none' if 'kiwi' not in asked else 'go'", SILENT, ""),
    "only pasted text": ([*OLD, person(f'<pasted_content id="a1">\n{RULE}\n</pasted_content id="a1">'), agent()], NEVER, SILENT, ""),
    "the first turn of all": ([person(RULE), agent()], YES, WOKEN, RULE),
    "the agent's words go along": ([*OLD, agent("Shall all files go in kiwi?"), person("yes always"), agent()], SAY % "'yes always' if 'Shall all files go in kiwi?' in asked else 'none'", WOKEN, "yes always"),
    "odd signs": ([*OLD, person('кажды файл "kiwi" \u202e\U0001f95d\u0000 \\ %s {x}'), agent()], SAY % r"'кажды файл \"kiwi\"'", WOKEN, "кажды файл"),
    "a lone half of a sign": ([*OLD, person("kiwi \ud83e only"), agent()], SAY % "'none'", SILENT, ""),
    "a very long message": ([*OLD, person("word " * 400_000 + RULE), agent()], SAY % f"{RULE!r} if len(asked) > 2_000_000 else 'none'", WOKEN, RULE),
    "a turn of 60 MB": ([*OLD, person(RULE), *[agent("x" * 1_000_000)] * 60], YES, WOKEN, RULE),
    "slow": ([*OLD, person(RULE), agent()], "import time; time.sleep(60)", LOGGED, "no answer within 5 seconds"),
    "nonsense": ([*OLD, person(RULE), agent()], SAY % "'<html>502 Bad Gateway</html>'", LOGGED, "not in the user's words"),
    "only in the save": ([*OLD, person(RULE), *call("mcp__tabula__remember", text=MEMORY), agent()], SAY % repr(MEMORY), LOGGED, "not in the user's words"),
    "no JSON": ([*OLD, person(RULE), agent()], "print('hello')", LOGGED, "claude ended with 0"),
    "other JSON": ([*OLD, person(RULE), agent()], "print('[1]')", LOGGED, "claude ended with 0"),
    "an empty answer": ([*OLD, person(RULE), agent()], SAY % "''", LOGGED, "claude said"),
    "only signs": ([*OLD, person(RULE), agent()], SAY % "'...'", LOGGED, "not in the user's words"),
    "token refused": ([*OLD, person(RULE), agent()], "import json; print(json.dumps({'is_error': True, 'result': 'Invalid API key'})); raise SystemExit(1)", LOGGED, "Invalid API key"),
    "it breaks": ([*OLD, person(RULE), agent()], "raise SystemExit('no memory left')", LOGGED, "no memory left"),
    "a huge answer": ([*OLD, person(RULE), agent()], "print('x' * 20_000_000)", LOGGED, "claude ended with 0"),
}


def codex(text, kind="UserMessage", **more):
    return {"type": "event_msg", "payload": {"type": "item_completed", "item": {"type": kind, "content": [{"type": "text", "text": text}], **more}}}


def meta(originator="codex-tui", source="cli"):
    return {"type": "session_meta", "payload": {"originator": originator, "source": source}}


def saves(status="completed", tool="remember", **given):
    return codex("", "McpToolCall", server="tabula", tool=tool, arguments=given, status=status, result={"content": [], "isError": status != "completed"})


def step(kind, text="", *calls, **more):
    return {"type": kind, "status": "DONE", "content": text, **({"tool_calls": [{"name": name, "args": {}} for name in calls]} if calls else {}), **more}


def typed(text):
    return step("USER_INPUT", f"<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>")


BEFORE = [codex("Shall all files go in kiwi?", "AgentMessage"), {"type": "event_msg", "payload": {"type": "task_complete"}}]
ANSWERED = [typed("hello"), step("PLANNER_RESPONSE", "Shall all files go in kiwi?")]
SEEN = SAY % f"{RULE!r} if 'Shall all files go in kiwi?' in asked and 'hello' not in asked else 'none'"
# name: (program, records, more of the event, stand-in for claude, whether the agent goes on or gets a logged failure)
ELSEWHERE = {
    "codex, not saved": ("codex", [meta(), codex("hello"), *BEFORE, codex(RULE), codex("ok", "AgentMessage")], {}, SEEN, True),
    "codex, no ruling": ("codex", [meta(), *BEFORE, codex("how far are we?")], {}, NO, False),
    "codex, saved": ("codex", [meta(), *BEFORE, codex(RULE), saves(text=RULE)], {}, compare([RULE]), False),
    "codex, partially saved": ("codex", [meta(), *BEFORE, codex(OTHER), saves(tool="change", old=RULE, new=MEMORY), codex(RULE)],
                               {}, compare([MEMORY], RULE), True),
    "codex, check failed": ("codex", [meta(), *BEFORE, codex(OTHER), saves(text=MEMORY), codex(RULE)],
                            {}, "raise SystemExit('model unavailable')", LOGGED),
    "codex, refused to save": ("codex", [meta(), *BEFORE, codex(RULE), saves("failed", text=RULE)], {}, compare([], RULE), True),
    "codex, saved in the turn before": ("codex", [meta(), saves(text=RULE), *BEFORE, codex(RULE)], {}, compare([], RULE), True),
    "codex, has spoken already": ("codex", [meta(), codex(RULE)], {"stop_hook_active": True}, NEVER, False),
    "codex exec": ("codex", [meta("codex_exec", "exec"), codex(RULE)], {}, NEVER, False),
    "codex, a subagent": ("codex", [meta(source={"subagent": {}}), codex(RULE)], {}, NEVER, False),
    "agy, not saved": ("antigravity", [*ANSWERED, typed(RULE), step("PLANNER_RESPONSE", "ok")], {}, SEEN, True),
    "agy, no ruling": ("antigravity", [*ANSWERED, typed("how far are we?"), step("PLANNER_RESPONSE", "far")], {}, NO, False),
    "agy, saved": ("antigravity", [*ANSWERED, typed(RULE), step("PLANNER_RESPONSE", tool_calls=[{"name": "mcp_tabula_remember", "args": {"text": RULE}}]),
                                   step("GENERIC", "saved"), step("PLANNER_RESPONSE", "ok")], {}, compare([RULE]), False),
    "agy, check failed": ("antigravity", [*ANSWERED, typed(OTHER), typed(RULE), step("PLANNER_RESPONSE", "ok")],
                          {}, "raise SystemExit('model unavailable')", LOGGED),
    "agy, partially saved": ("antigravity", [*ANSWERED, typed(OTHER), typed(RULE), step("PLANNER_RESPONSE", tool_calls=[
        {"name": "mcp_tabula_remember", "args": {"text": RULE}},
        {"name": "call_mcp_tool", "args": {"ServerName": "tabula", "ToolName": "change", "Arguments": {"old": RULE, "new": MEMORY}}},
    ]), step("GENERIC", status="ERROR"), step("GENERIC", "changed"), step("PLANNER_RESPONSE", "ok")], {}, compare([MEMORY], RULE), True),
    "agy, refused to save": ("antigravity", [*ANSWERED, typed(RULE), step("PLANNER_RESPONSE", "", "mcp_tabula_remember"), step("GENERIC", status="ERROR"), step("PLANNER_RESPONSE", "ok")], {}, YES, True),
    "agy, judged at the end before": ("antigravity", [typed(RULE), step("PLANNER_RESPONSE", "ok"), step("SYSTEM_MESSAGE", "[Message]"), step("PLANNER_RESPONSE", "ok")], {}, NEVER, False),
    "agy, has spoken already": ("antigravity", [typed(RULE), step("PLANNER_RESPONSE", "ok")], {"continuationActive": True}, NEVER, False),
    "agy -p": ("antigravity", [typed(RULE), step("PLANNER_RESPONSE", "ok")], {"conversationId": "not typed", "rootConversationId": "not typed"}, NEVER, False),
    "agy, a subagent": ("antigravity", [typed(RULE), step("PLANNER_RESPONSE", "ok")], {"rootConversationId": "another"}, NEVER, False),
}


def result_of(done, folder):
    log = Path(folder, "ruling_saved.log")
    return done.returncode, done.stdout.decode(), done.stderr.decode(), log.read_text("utf-8") if log.exists() else ""


def play_elsewhere(name):
    program, records, more, stand_in, _ = ELSEWHERE[name]
    folder = tempfile.mkdtemp()
    try:
        for file in ("ruling_saved.py", "tabula_hook.py"):
            shutil.copy(os.path.join(HERE, file), folder)
        path, own = os.path.join(folder, "t.jsonl"), os.path.join(folder, "brain", "c1")
        os.makedirs(own)
        with open(os.path.join(folder, "history.jsonl"), "w") as file:
            file.write('{"display":"hello","conversationId":"c1"}\n')
        with open(path, "w", encoding="utf-8", newline="\n") as file:
            file.write("".join(json.dumps(record, separators=(",", ":")) + "\n" for record in records))
        said = {"session_id": "s", "transcript_path": path} if program == "codex" else \
            {"conversationId": "c1", "rootConversationId": "c1", "transcriptPath": path, "artifactDirectoryPath": own}
        done = subprocess.run([sys.executable, "-c", START, folder, stand_in, program], input=json.dumps({**said, **more}).encode(), capture_output=True)
        return result_of(done, folder)
    finally:
        shutil.rmtree(folder)


def play(name):
    records, stand_in, _, _ = CASES[name]
    folder = tempfile.mkdtemp(prefix="ruling saved ü ")
    try:
        shutil.copy(os.path.join(HERE, "ruling_saved.py"), folder)
        path = os.path.join(folder, "a b.jsonl")
        with open(path, "w", encoding="utf-8", newline="\n") as file:
            file.write('{"type":"half a li\n' + "".join(json.dumps(record, separators=(",", ":")) + "\n" for record in records))
        said = json.dumps({"session_id": "s", "transcript_path": path, "prompt_id": "now", "stop_hook_active": False})
        done = subprocess.run([sys.executable, "-c", START, folder, stand_in], input=said.encode(), capture_output=True)
        return result_of(done, folder)
    finally:
        shutil.rmtree(folder)


def clean_env(path_dir, home):
    env = {
        name: value
        for name, value in os.environ.items()
        if name.upper() not in ("PATH", "HOME", "USERPROFILE", "CLAUDE_CONFIG_DIR", "CLAUDE_PROJECT_DIR", "CODEX_HOME")
    }
    return env | {"PATH": path_dir, "HOME": home, "USERPROFILE": home}


def make_bin(folder, name, code=None):
    helper = None
    if code is not None:
        helper = os.path.join(folder, f"_{name}_stub.py")
        with open(helper, "w", encoding="utf-8") as file:
            file.write(code)
    program = os.path.join(folder, name + (".cmd" if os.name == "nt" else ""))
    if os.name == "nt":
        body = f'@echo off\r\n"{sys.executable}" "{helper}" %*\r\n' if helper else "@echo off\r\nexit /b 1\r\n"
    else:
        body = f'#!/bin/sh\nexec "{sys.executable}" "{helper}" "$@"\n' if helper else "#!/bin/sh\nexit 1\n"
    with open(program, "w", encoding="utf-8") as file:
        file.write(body)
    os.chmod(program, 0o755)
    return program


def write_tabula_settings(home, program, url, token):
    if program == "claude":
        with open(os.path.join(home, ".claude.json"), "w", encoding="utf-8") as file:
            json.dump({"mcpServers": {"tabula": {"type": "http", "url": url, "headers": {"Authorization": f"Bearer {token}"}}}}, file)
    elif program == "codex":
        os.makedirs(os.path.join(home, ".codex"), exist_ok=True)
        with open(os.path.join(home, ".codex", "config.toml"), "w", encoding="utf-8") as file:
            file.write(f'[mcp_servers.tabula]\nurl = "{url}"\nhttp_headers = {{ Authorization = "Bearer {token}" }}\n')
    else:
        os.makedirs(os.path.join(home, ".gemini", "config"), exist_ok=True)
        with open(os.path.join(home, ".gemini", "config", "mcp_config.json"), "w", encoding="utf-8") as file:
            json.dump({"mcpServers": {"tabula": {"serverUrl": url, "headers": {"Authorization": f"Bearer {token}"}}}}, file)


class FakeTabula:
    """In-process loopback HTTP server standing in for Tabula's POST /rulings."""

    def __init__(self, handler):
        self.calls = []
        self._handler = handler
        outer = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.0"

            def do_POST(self):
                length = int(self.headers.get("Content-Length", "0"))
                raw = self.rfile.read(length)
                auth = self.headers.get("Authorization", "")
                outer.calls.append((self.path, auth, raw))
                status, payload = outer._handler(self.path, auth, raw)
                if status is None:
                    return
                try:
                    self.send_response(status)
                    self.send_header("Content-Type", "application/json" if status == 200 else "text/plain")
                    self.send_header("Content-Length", str(len(payload)))
                    self.end_headers()
                    self.wfile.write(payload)
                except OSError:
                    pass

            def log_message(self, format, *args):
                pass

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self._server.server_address[1]
        self.url = f"http://127.0.0.1:{self.port}/mcp"
        self._thread = threading.Thread(target=self._server.serve_forever, daemon=True)

    def __enter__(self):
        self._thread.start()
        return self

    def __exit__(self, *args):
        self._server.shutdown()
        self._server.server_close()


def run_hook_real(program, records, env, timeout_override=None, more=None):
    folder = tempfile.mkdtemp()
    try:
        for file in ("ruling_saved.py", "tabula_hook.py"):
            shutil.copy(os.path.join(HERE, file), folder)
        path = os.path.join(folder, "t.jsonl")
        with open(path, "w", encoding="utf-8", newline="\n") as file:
            file.write("".join(json.dumps(record, separators=(",", ":")) + "\n" for record in records))
        if program == "claude":
            said = {"session_id": "s", "transcript_path": path, "prompt_id": "now", "stop_hook_active": False}
            args = []
        elif program == "codex":
            said = {"session_id": "s", "transcript_path": path}
            args = ["codex"]
        else:
            own = os.path.join(folder, "brain", "c1")
            os.makedirs(own)
            with open(os.path.join(folder, "history.jsonl"), "w", encoding="utf-8") as file:
                file.write('{"display":"hello","conversationId":"c1"}\n')
            said = {"conversationId": "c1", "rootConversationId": "c1", "transcriptPath": path, "artifactDirectoryPath": own}
            args = ["antigravity"]
        if more:
            said.update(more)
        if timeout_override is None:
            cmd = [sys.executable, os.path.join(folder, "ruling_saved.py"), *args]
        else:
            runner = f"import sys; sys.path.insert(0, {folder!r}); sys.argv = [{os.path.join(folder, 'ruling_saved.py')!r}, *{args!r}]; import ruling_saved; ruling_saved.SECONDS = {timeout_override!r}; sys.exit(ruling_saved.main())"
            cmd = [sys.executable, "-c", runner]
        done = subprocess.run(cmd, input=json.dumps(said).encode(), capture_output=True, env=env)
        return result_of(done, folder)
    finally:
        shutil.rmtree(folder)


def sample_records(program, text=RULE, saved_text=None):
    if program == "claude":
        saves_call = call("mcp__tabula__remember", text=saved_text) if saved_text else []
        return [*OLD, agent("Shall all files go in kiwi?"), person(text), *saves_call, agent()]
    if program == "codex":
        saves_call = [saves(text=saved_text)] if saved_text else []
        return [meta(), *BEFORE, codex(text), *saves_call, codex("ok", "AgentMessage")]
    saves_call = (
        [step("PLANNER_RESPONSE", tool_calls=[{"name": "mcp_tabula_remember", "args": {"text": saved_text}}]), step("GENERIC", "saved")]
        if saved_text
        else []
    )
    return [*ANSWERED, typed(text), *saves_call, step("PLANNER_RESPONSE", "ok")]


class RulingSaved(unittest.TestCase):
    maxDiff = None

    def check_failure(self, line, log, cause):
        self.assertIn("Could not check for unsaved rulings", line)
        self.assertIn(cause, line)
        self.assertIn(RULE, line)
        self.assertNotIn("\n", line)
        self.assertIn(cause, log)
        self.assertEqual(log.count("\n"), 1)

    def test_cases(self):
        with ThreadPoolExecutor(16) as pool:
            for name, (code, out, err, log) in zip(CASES, pool.map(play, CASES)):
                _, _, wanted, words = CASES[name]
                with self.subTest(name):
                    if wanted == WOKEN:
                        self.assertEqual((code, out, log), (2, "", ""), err)
                        for quote in words if isinstance(words, tuple) else (words,):
                            self.assertIn(quote, err)
                        self.assertNotIn("Two decisions.", err)
                        self.assertNotIn("\n", err)
                    elif wanted == SILENT:
                        self.assertEqual((code, out, err, log), (0, "", "", ""))
                    else:
                        self.assertEqual((code, out), (2, ""))
                        self.check_failure(err, log, words)

    def test_codex_and_antigravity(self):
        with ThreadPoolExecutor(16) as pool:
            for name, (code, out, err, log) in zip(ELSEWHERE, pool.map(play_elsewhere, ELSEWHERE)):
                program, *_, goes_on = ELSEWHERE[name]
                with self.subTest(name):
                    if not goes_on:
                        self.assertEqual((code, out, err, log), (0, "", "", ""))
                        continue
                    if program == "codex":
                        self.assertEqual((code, out), (2, ""))
                        line = err
                    else:
                        self.assertEqual((code, err), (0, ""))
                        self.assertEqual(json.loads(out)["decision"], "continue")
                        line = json.loads(out)["reason"]
                    if goes_on == LOGGED:
                        self.check_failure(line, log, "model unavailable")
                        self.assertIn(OTHER, line)
                    else:
                        self.assertFalse(log)
                        self.assertIn(RULE, line)

    def direct(self, given, wanted, **more):
        folder = tempfile.mkdtemp()
        try:
            shutil.copy(os.path.join(HERE, "ruling_saved.py"), folder)
            path = os.path.join(folder, "t.jsonl")
            with open(path, "w", encoding="utf-8") as file:
                file.write("".join(json.dumps(record, separators=(",", ":")) + "\n" for record in [*OLD, person(RULE), agent()]))
            done = subprocess.run([sys.executable, os.path.join(folder, "ruling_saved.py")], input=given.replace(b"PATH", json.dumps(path).encode()), capture_output=True, **more)
            self.assertEqual((done.returncode, done.stdout), (wanted, b""))
            log = os.path.join(folder, "ruling_saved.log")
            if not os.path.exists(log):
                return done.stderr.decode(), ""
            with open(log, encoding="utf-8") as file:
                return done.stderr.decode(), file.read()
        finally:
            shutil.rmtree(folder)

    def test_path_matrix_routes_to_claude_or_tabula(self):
        token = "secret-tabula-token-999"
        for bins in (["agy"], ["codex"], ["claude"], []):
            has_claude = "claude" in bins
            for program in ("claude", "codex", "antigravity"):
                for found_rulings in ([], [RULE]):
                    with self.subTest(bins=bins, program=program, found=bool(found_rulings)), tempfile.TemporaryDirectory() as home:
                        path_dir = os.path.join(home, "bin")
                        os.makedirs(path_dir)
                        claude_calls_file = os.path.join(home, "claude_calls.json")
                        claude_stub = (
                            "import json, sys\n"
                            f"open({claude_calls_file!r}, 'w', encoding='utf-8').write(json.dumps({{'argv': sys.argv[1:], 'stdin': sys.stdin.buffer.read().decode('utf-8')}}))\n"
                            f"print(json.dumps({{'is_error': False, 'result': {((found_rulings[0]) if found_rulings else 'none')!r}}}))\n"
                        )
                        for name in bins:
                            make_bin(path_dir, name, claude_stub if name == "claude" else None)

                        def handle(path, auth, raw, reply_list=found_rulings):
                            if path != "/rulings" or auth != f"Bearer {token}":
                                return 401, b"bad auth"
                            return 200, json.dumps({"rulings": reply_list}).encode("utf-8")

                        with FakeTabula(handle) as server:
                            write_tabula_settings(home, program, server.url, token)
                            env = clean_env(path_dir if bins else "", home)
                            records = sample_records(program, text=RULE + "\nsecond line", saved_text=MEMORY)
                            code, out, err, log = run_hook_real(program, records, env)
                            self.assertEqual(log, "")
                            if has_claude:
                                self.assertEqual(server.calls, [], "must ask claude, not tabula")
                                recorded = json.loads(Path(claude_calls_file).read_text("utf-8"))
                                self.assertIn("--setting-sources", recorded["argv"])
                                self.assertIn("--strict-mcp-config", recorded["argv"])
                                self.assertIn("--no-session-persistence", recorded["argv"])
                            else:
                                self.assertEqual(len(server.calls), 1, "must ask tabula POST /rulings")
                                req_path, req_auth, req_body = server.calls[0]
                                self.assertEqual(req_path, "/rulings")
                                self.assertEqual(req_auth, f"Bearer {token}")
                                sent = json.loads(req_body)
                                self.assertEqual(sent["saved"], [MEMORY])
                                self.assertIn("\n", sent["messages"][0]["owner"])
                                self.assertIn("Shall all files go in kiwi?", sent["messages"][0]["before"])
                            if not found_rulings:
                                self.assertEqual((code, out, err, log), (0, "", "", ""))
                            elif program == "antigravity":
                                self.assertEqual((code, err), (0, ""))
                                answer = json.loads(out)
                                self.assertEqual(answer["decision"], "continue")
                                self.assertIn(RULE, answer["reason"])
                                self.assertNotIn("\n", answer["reason"])
                            else:
                                self.assertEqual((code, out), (2, ""))
                                self.assertIn(RULE, err)
                                self.assertNotIn("\n", err)

    def test_claude_present_and_failing_does_not_fall_back_to_tabula(self):
        token = "secret-tabula-token-888"
        failures = (
            ("not logged in", "import json, sys; print(json.dumps({'is_error': True, 'result': 'Not logged in'})); sys.exit(1)", "Not logged in"),
            ("crash", "import sys; sys.stderr.write('out of quota\\n'); sys.exit(1)", "out of quota"),
        )
        for label, stub_code, expected_cause in failures:
            for program in ("claude", "codex", "antigravity"):
                with self.subTest(label=label, program=program), tempfile.TemporaryDirectory() as home:
                    path_dir = os.path.join(home, "bin")
                    os.makedirs(path_dir)
                    make_bin(path_dir, "claude", stub_code)
                    with FakeTabula(lambda path, auth, raw: (200, b'{"rulings": []}')) as server:
                        write_tabula_settings(home, program, server.url, token)
                        code, out, err, log = run_hook_real(program, sample_records(program), clean_env(path_dir, home))
                        self.assertEqual(server.calls, [], "must not silently fall back to tabula when claude fails")
                        if program == "antigravity":
                            self.assertEqual((code, err), (0, ""))
                            line = json.loads(out)["reason"]
                        else:
                            self.assertEqual((code, out), (2, ""))
                            line = err
                        self.check_failure(line, log, expected_cause)

    def test_tabula_fallback_errors_and_edge_cases(self):
        token = "super-secret-bearer-token-42"

        # 1. Server status/parse/timeout/missing-settings errors report once and never leak token.
        cases = (
            ("refused token", lambda p, a, b: (401, b"a valid bearer token is needed"), "tabula refused the token", None),
            ("model broke", lambda p, a, b: (503, b"the decision model: llama-server ended"), "tabula answered with 503: the decision model", None),
            ("bad json", lambda p, a, b: (200, b"not json"), "tabula's answer can't be read", None),
            ("wrong shape", lambda p, a, b: (200, b'{"rulings": [1]}'), "tabula's answer can't be read", None),
            ("slow", lambda p, a, b: (time.sleep(2.0), (200, b'{"rulings": []}'))[1], "no answer from tabula within", 0.3),
        )
        for name, handler, expected_cause, timeout_override in cases:
            with self.subTest(name), tempfile.TemporaryDirectory() as home:
                with FakeTabula(handler) as server:
                    write_tabula_settings(home, "antigravity", server.url, token)
                    code, out, err, log = run_hook_real("antigravity", sample_records("antigravity"), clean_env("", home), timeout_override=timeout_override)
                    self.assertEqual((code, err), (0, ""))
                    line = json.loads(out)["reason"]
                    self.check_failure(line, log, expected_cause)
                    self.assertNotIn(token, line)
                    self.assertNotIn(token, log)

        # 2. Missing Tabula settings when claude is absent.
        with self.subTest("missing settings"), tempfile.TemporaryDirectory() as home:
            code, out, err, log = run_hook_real("codex", sample_records("codex"), clean_env("", home))
            self.assertEqual((code, out), (2, ""))
            self.check_failure(err, log, "tabula: it is not in the settings of Codex")

        # 3. Unreachable Tabula port when claude is absent.
        with self.subTest("unreachable"), tempfile.TemporaryDirectory() as home:
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                dead_port = sock.getsockname()[1]
            write_tabula_settings(home, "codex", f"http://127.0.0.1:{dead_port}/mcp", token)
            code, out, err, log = run_hook_real("codex", sample_records("codex"), clean_env("", home))
            self.assertEqual((code, out), (2, ""))
            self.check_failure(err, log, "tabula can't be reached")
            self.assertNotIn(token, err)
            self.assertNotIn(token, log)

        # 4. Multiline quote returned by Tabula is flattened to a single line, and lone surrogates stay valid UTF-8.
        with self.subTest("multiline quote and lone surrogate"), tempfile.TemporaryDirectory() as home:
            seen_bodies = []

            def handle(path, auth, raw):
                seen_bodies.append(json.loads(raw.decode("utf-8")))
                return 200, json.dumps({"rulings": [RULE.replace(" goes", "\ngoes")]}).encode("utf-8")

            with FakeTabula(handle) as server:
                write_tabula_settings(home, "claude", server.url, token)
                code, out, err, log = run_hook_real("claude", sample_records("claude", text="kiwi \ud83e " + RULE), clean_env("", home))
                self.assertEqual((code, out, log), (2, "", ""))
                self.assertIn(RULE, err)
                self.assertNotIn("\n", err)
                self.assertEqual(seen_bodies[0]["messages"][0]["owner"], "kiwi ? " + RULE)

    def test_no_transcript(self):
        self.assertEqual(self.direct(b'{"session_id":"s","transcript_path":"nowhere.jsonl","prompt_id":"now"}', 0), ("", ""))

    def test_no_input(self):
        line, log = self.direct(b"", 0)
        self.assertEqual(line, "")
        self.assertIn("JSONDecodeError", log)

    def test_the_installer_says_what_is_missing_without_claude(self):
        deploy = os.path.dirname(HERE)
        for there, said in ((["codex"], True), (["agy"], True), (["claude"], False), (["codex", "claude"], False), ([], False)):
            with self.subTest(there=there), tempfile.TemporaryDirectory() as home:
                for name in there:
                    make_bin(home, name)
                token = os.path.join(home, "token")
                with open(token, "w", encoding="utf-8") as file:
                    file.write("made-up-token\n")
                env = clean_env(home if there else "", home)
                done = subprocess.run([sys.executable, os.path.join(deploy, "agents.py"), "show", deploy, "tabula", "http://127.0.0.1:1/mcp", token, "list", "{}"],
                                      capture_output=True, env=env, cwd=home, encoding="utf-8")
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertEqual("Tabula's own model on this machine" in done.stdout, said, done.stdout)
                self.assertEqual("finds fewer missed decisions" in done.stdout, said, done.stdout)


if __name__ == "__main__":
    unittest.main()
