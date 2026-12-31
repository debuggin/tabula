"""Runs the hook as Claude Code, Codex and Antigravity do, as a program of its own, against a server that answers what each test wants, or does harm.

python deploy/hooks/test_tabula_hook.py    on any system; nothing outside a temporary folder is touched
"""

import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HOOK = Path(__file__).with_name("tabula_hook.py")
# The hook with another time limit: a loaded machine makes also a healthy server late, and only two tests are about that.
START = "import runpy, sys; hook = runpy.run_path(sys.argv[1]); hook['main'].__globals__.update(TIME=float(sys.argv[2])); hook['main']()"
BOUNDARY = '{"type":"system","subtype":"compact_boundary"}\n'


def fenced(*lines):
    return "\n".join(
        ["<tabula-stored-data>", "The user's rulings here bind your work.", *lines, "</tabula-stored-data>"]
    )


# A memory as many are: the first line only names what the others say.
LIST = "The lamps are lit by these:\n- the \"old\" one: Ann;\n\n- the new one | 0.50: nobody.\n  Never two at once."


class Fake:
    """A server: `answers` gives for a tool and its arguments the text, or a function that does something else with the line."""

    def __init__(self, answers):
        self.asked, fake = [], self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_POST(self):
                asked = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["params"]
                fake.asked.append((asked["name"], asked["arguments"], dict(self.headers)))
                answer = answers(asked["name"], asked["arguments"])
                if callable(answer):
                    return answer(self)
                refused = isinstance(answer, Exception)
                result = {"content": [{"type": "text", "text": str(answer)}], "isError": refused}
                send(self, json.dumps({"jsonrpc": "2.0", "id": 1, "result": result}).encode())

        class Server(ThreadingHTTPServer):
            request_queue_size = 128

            def handle_error(self, *_):
                pass  # the hook does not wait for one that is late

        self.server = Server(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, args=(0.01,), daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def send(handler, body, status=200):
    handler.send_response(status)
    handler.send_header("Content-Length", str(len(body)))
    handler.end_headers()
    handler.wfile.write(body)


class HookTest(unittest.TestCase):
    limit = 20

    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.transcript = self.folder / "talk.jsonl"
        self.transcript.write_text(BOUNDARY, "utf-8")
        self.found, self.texts = [], {}
        self.tabula, self.another = Fake(self.of_tabula), Fake(lambda *_: "")
        self.addCleanup(self.tabula.close)
        self.addCleanup(self.another.close)
        # Whatever happens, no other server hears of it.
        self.addCleanup(lambda: self.assertEqual(self.another.asked, []))
        self.settle(self.tabula.port)

    def settle(self, port):
        def entry(port):
            headers = {"Authorization": "Bearer t", "Project": "alpha"}
            return {"type": "http", "url": f"http://127.0.0.1:{port}/mcp", "headers": headers}

        servers = {"tabula": entry(port), "another": entry(self.another.port)}
        (self.folder / ".claude.json").write_text(json.dumps({"mcpServers": servers}), "utf-8")

    # What the server answers, in the words of the real one

    def of_tabula(self, tool, given):
        if tool == "recall":
            lines = [f"{memory} {likeness:.2f} alpha | {text}" for memory, likeness, text in self.found]
            others = [f"## {n}. {question}\nnothing found" for n, question in enumerate(given["questions"][1:], 2)]
            return fenced(f"## 1. {given['questions'][0]}", *(lines or ["nothing found"]), *others)
        if given["id"] not in self.texts:
            return ValueError(f"There is no memory '{given['id']}'")
        text, by = self.texts[given["id"]]
        head = f"{given['id']} alpha" + (" gone since 2026-12-26T10:00:00+00:00" if by else "")
        history = ["", "History:", f"2026-12-26T10:00:00+00:00 {by}"] if by else []
        return fenced(head, "created 2026-12-20T10:00:00+00:00", "source: the user", text, *history)

    # Running it

    def run_hook(self, event, raw=None, **more):
        event = {
            "session_id": "s1",
            "transcript_path": str(self.transcript),
            "cwd": str(self.folder),
            "model": "m",
            **event,
        }
        kept = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE")}
        raw = json.dumps(event).encode() if raw is None else raw
        started = time.monotonic()
        done = subprocess.run(
            [sys.executable, "-I", "-S", "-c", START, str(HOOK), str(self.limit)], input=raw, capture_output=True, timeout=60,
            env={**kept, "CLAUDE_CONFIG_DIR": str(self.folder), **more},
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )  # fmt: skip
        self.took = time.monotonic() - started
        self.assertEqual((done.returncode, done.stderr), (0, b""))
        if not done.stdout:
            return ""
        said = json.loads(done.stdout)["hookSpecificOutput"]
        self.assertEqual(said["hookEventName"], event["hook_event_name"])
        with open(self.transcript, "a", encoding="utf-8", errors="surrogatepass") as file:
            file.write(
                json.dumps({"type": "attachment", "content": [said["additionalContext"]]}, ensure_ascii=False) + "\n"
            )
        return said["additionalContext"]

    def message(self, prompt="may the branch be deleted now?", **more):
        return self.run_hook({"hook_event_name": "UserPromptSubmit", "prompt": prompt}, **more)

    def act(self, tool, given, **more):
        return self.run_hook({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": given, **more})

    def compaction(self):
        return self.run_hook({"hook_event_name": "SessionStart", "source": "compact"})

    def log(self):
        file = self.folder / "tabula_hook.log"
        return file.read_text("utf-8").splitlines() if file.exists() else []


class Ordinary(HookTest):
    def test_a_message_shows_at_most_three_from_the_floor_up(self):
        self.found = [(f"t-2222{c}", 0.36, c * 300) for c in "345678"]
        lines = self.message().splitlines()
        self.assertEqual(lines, ["Rulings on this, in tabula:"] + [f"t-2222{c} | {c * 300}" for c in "345"])
        self.transcript.write_text(BOUNDARY, "utf-8")
        self.found = [("t-22223", 0.36, "at floor"), ("t-22224", 0.35, "just below"), ("t-22225", 0.05, "far")]
        self.assertEqual(self.message().splitlines(), ["Rulings on this, in tabula:", "t-22223 | at floor"])
        self.assertEqual(self.message(), "", "only rulings below the floor remain")
        for found in (
            [("t-33333", 0.35, "just below"), ("t-33334", 0.05, "far")],
            [("t-33335", -0.10, "negative")],
            [],
        ):
            self.transcript.write_text(BOUNDARY, "utf-8")
            self.found = found
            self.assertEqual(self.message(), "")
        self.transcript.write_text(BOUNDARY, "utf-8")
        self.found = [("t-22223", 0.30, "the lamp"), ("t-22223", 0.36, "see question 1"), ("t-22224", 0.35, "the door")]
        self.assertEqual(self.message().splitlines(), ["Rulings on this, in tabula:", "t-22223 | the lamp"])

    def test_an_act_still_shows_the_nearest_three_below_the_floor(self):
        self.found = [(f"t-2222{c}", 0.35, c * 300) for c in "345678"]
        lines = self.act("Bash", {"command": "rm lamp"}).splitlines()
        self.assertEqual(lines, ["Rulings on this, in tabula:"] + [f"t-2222{c} | {c * 300}" for c in "345"])
        self.found = [("t-33333", 0.05, "far")]
        self.assertIn("t-33333 | far", self.act("Bash", {"command": "git push"}))

    def test_the_longest_memories_are_shown_whole(self):
        self.found = [(f"t-2222{c}", 0.9, c * 880) for c in "345"]
        self.assertEqual(self.message().splitlines()[1:], [f"t-2222{c} | {c * 880}" for c in "345"])

    def test_a_memory_of_several_lines_is_shown_whole_once(self):
        linked = "\n  linked to it in beta: t-22229 | The lamp is blue."
        self.found = [("t-22223", 0.9, LIST), ("t-22224", 0.8, LIST + "!" + linked), ("t-22225", 0.7, LIST + "?\n3 more left out: ask it alone")]
        whole = f"Rulings on this, in tabula:\nt-22223 | {LIST}\nt-22224 | {LIST}!\nt-22225 | {LIST}?"
        two = "The lamp hangs over the old door. Who may take it down before winter?"
        for prompt in ("who may light it?", two):
            self.transcript.write_text(BOUNDARY, "utf-8")
            self.assertEqual(self.message(prompt), whole)
            self.assertEqual(self.message(prompt), "", "it was read")
        self.transcript.write_text(BOUNDARY, "utf-8")
        self.assertEqual(self.act("Bash", {"command": "rm lamp"}), whole)

    def test_a_memory_of_which_only_the_beginning_was_seen_is_not_read(self):
        self.found = [("t-22223", 0.9, LIST)]
        with open(self.transcript, "a", encoding="utf-8") as file:
            file.write(json.dumps({"content": f"t-22223 | {LIST.splitlines()[0]}"}) + "\n")
        self.assertIn(LIST, self.message())

    def test_what_was_read_makes_room_for_the_next_until_a_compaction(self):
        self.found = [(f"t-2222{c}", 0.9, f"the lamp {c}") for c in "34567"]
        self.assertEqual([line[:7] for line in self.message().splitlines()[1:]], ["t-22223", "t-22224", "t-22225"])
        self.assertEqual([line[:7] for line in self.message().splitlines()[1:]], ["t-22226", "t-22227"])
        self.assertEqual(self.message(), "")
        with open(self.transcript, "a", encoding="utf-8") as file:
            file.write(BOUNDARY)
        self.assertEqual([line[:7] for line in self.message().splitlines()[1:]], ["t-22223", "t-22224", "t-22225"])

    def test_a_text_is_asked_about_as_a_whole_and_by_its_sentences(self):
        self.message("the lamp " * 400 + "hangs")
        whole = " ".join(["the lamp"] * 400) + " hangs"
        self.assertEqual(self.tabula.asked[0][1]["questions"], [whole])
        self.message("The lamp hangs over the old door. Ok.\nWho may take it down before winter?")
        sentences = ["The lamp hangs over the old door.", "Who may take it down before winter?"]
        asked = ["The lamp hangs over the old door. Ok. Who may take it down before winter?", *sentences]
        self.assertEqual(self.tabula.asked[1][1]["questions"], asked)

    def test_a_ruling_that_several_sentences_find_is_shown_once_with_its_text(self):
        self.found = [("t-22223", 0.4, "the lamp"), ("t-22224", 0.5, "the door"), ("t-22223", 0.6, "see question 1")]
        self.assertEqual(self.message().splitlines()[1:], ["t-22223 | the lamp", "t-22224 | the door"])

    def test_a_notice_is_asked_about_by_its_content(self):
        self.message(
            "<task-notification><task-id>x1</task-id><summary>Agent done</summary><result>The lamp hangs</result></task-notification>"
        )
        self.assertEqual(self.tabula.asked[0][1]["questions"], ["Agent done The lamp hangs"])

    def test_the_mere_notice_of_an_end_asks_nobody(self):
        self.found = [("t-22223", 0.9, "one")]
        ended = (
            "<task-notification>\n<task-id>x1</task-id>\n<status>completed</status>\n<summary>Agent done</summary>\n"
            "<result>The lamp\nhangs</result>\n</task-notification>"
        )
        for notice in (ended, f"{ended}\n{ended}\n", ended.replace("completed", "failed")):
            self.assertEqual(self.message(notice), "")
        self.assertEqual(self.tabula.asked, [])
        event = "<task-notification>\n<summary>Monitor</summary>\n<event><status>up</status></event>\n</task-notification>"
        for message in (
            f"{ended}\nwho may take the lamp?",
            f"you were told this:\n{ended}",
            f"{ended}\nand then\n{ended}",
            f"{ended}\n{event}",
            event,
        ):
            self.transcript.write_text(BOUNDARY, "utf-8")
            self.assertIn("t-22223", self.message(message), message)

    def test_an_act_that_changes_nothing_asks_nobody(self):
        for command in ("ls", "git status", "git log --grep=merge", "cat warm.txt", "echo rm", "git diff"):
            self.assertEqual(self.act("Bash", {"command": command}), "", command)
        self.assertEqual(self.tabula.asked, [])
        for command in (
            "rm old_lamp.txt",
            "cd a && git -C b merge --ff-only c",
            "git worktree add w -b c",
            "docker volume rm v",
            "git branch -d x",
        ):
            self.act("Bash", {"command": command})
        self.assertEqual(len(self.tabula.asked), 5)

    def test_the_settings_of_a_project_hold_below_its_folder_too(self):
        own = json.loads((self.folder / ".claude.json").read_text())["mcpServers"]
        own["tabula"]["headers"]["Project"] = "of the project"
        (self.folder / ".mcp.json").write_text(json.dumps({"mcpServers": own}))
        deeper = self.folder / "a" / "b"
        deeper.mkdir(parents=True)
        self.run_hook({"hook_event_name": "UserPromptSubmit", "prompt": "go on with the lamp", "cwd": str(deeper)})
        self.assertEqual(self.tabula.asked[-1][2]["Project"], "of the project")

    def test_a_subagent_has_its_own_view(self):
        self.found = [("t-22223", 0.9, "one")]
        self.message()
        own = self.folder / "talk" / "subagents" / "agent-a7.jsonl"
        own.parent.mkdir(parents=True)
        own.write_text(BOUNDARY)
        self.assertIn("t-22223", self.act("Bash", {"command": "git merge x of the branch"}, agent_id="a7"))


class AfterCompaction(HookTest):
    def said_by_tabula(self, *calls):
        with open(self.transcript, "a") as file:
            for n, (tool, text) in enumerate(calls):
                use = {"type": "tool_use", "id": f"c{n}", "name": f"mcp__tabula__{tool}", "input": {}}
                result = {"type": "tool_result", "tool_use_id": f"c{n}", "content": [{"type": "text", "text": text}]}
                for kind, part in (("assistant", use), ("user", result)):
                    file.write(json.dumps({"type": kind, "message": {"content": [part]}}, separators=(",", ":")) + "\n")
            file.write(BOUNDARY)

    def test_all_that_holds_each_once_and_never_a_replaced_one(self):
        self.texts = {
            "t-22222": ("old", "replaced by t-22223"), "t-22223": ("new one", None), "t-22224": ("gone", "forgotten"),
            "t-22225": ("looked up twice", None), "t-22227": ("looked up", None),
        }  # fmt: skip
        self.said_by_tabula(
            ("remember", "saved t-22222 alpha"),
            ("change", "changed t-22224 alpha"),
            ("recall", fenced("## 1. q", "t-22227 0.80 alpha | looked up", "t-22225 0.70 alpha | looked up twice")),
            ("read", fenced("t-22225 alpha", "looked up twice")),
        )
        shown = self.compaction()
        self.assertEqual(shown.splitlines()[1:], [
            "Ruled since the compaction before:", "t-22223 | new one",
            "You had looked these up most often:", "t-22225 | looked up twice", "t-22227 | looked up",
        ])  # fmt: skip

    def test_too_much_is_named_and_can_be_read(self):
        ids = [f"t-2{a}{b}22" for a in "23456789bc" for b in "23456789bcdfg"]
        self.texts = {memory: ("y" * 200, None) for memory in ids}
        self.said_by_tabula(*(("remember", f"saved {memory} alpha") for memory in ids))
        shown = self.compaction()
        self.assertLess(len(shown), 10000)
        last = shown.splitlines()[-1]
        self.assertTrue(last.startswith("Left out; read shows each: t-"))
        self.assertTrue(all(memory in shown for memory in ids))

    def test_an_id_that_is_no_memory_holds_back_none_of_the_others(self):
        self.texts = {"t-22223": ("new one", None)}
        self.said_by_tabula(
            ("remember", "saved t-22223 alpha"),
            ("recall", fenced("## 1. q", "t-22223 0.80 alpha | it speaks of t-99999")),
        )
        self.assertEqual(
            self.compaction().splitlines()[1:], ["Ruled since the compaction before:", "t-22223 | new one"]
        )
        self.texts = {}
        self.said_by_tabula(("remember", "saved t-22223 alpha"))
        self.assertIn("tabula: it refuses read: There is no memory 't-22223'", self.compaction())


class Harm(HookTest):
    """Whatever the server does, the agent works on: no error, no wait, one line with the cause, once, and the cause in the log."""

    def suffers(self, cause):
        shown = self.message()
        self.assertIn(cause, shown)
        self.assertEqual(len(shown.splitlines()), 1, shown)
        self.assertEqual(self.message(), "", "said once")
        self.assertEqual(len(self.log()), 1)
        self.assertIn(cause, self.log()[0])

    def answers(self, answer):
        bad = Fake(lambda *_: answer)
        self.addCleanup(bad.close)
        self.settle(bad.port)

    def test_down(self):
        free = Fake(None)
        free.close()
        self.settle(free.port)
        self.suffers("tabula: ")

    def test_slow(self):
        self.limit = 3
        self.answers(lambda handler: time.sleep(30))
        self.suffers("tabula: no answer in time")
        self.assertLess(self.took, 20)

    def test_drips(self):
        def drip(handler):
            handler.send_response(200)
            handler.end_headers()
            for _ in range(300):
                handler.wfile.write(b" ")
                time.sleep(0.1)

        self.limit = 3
        self.answers(drip)
        self.suffers("tabula: no answer in time")
        self.assertLess(self.took, 20)

    def test_refuses_the_token(self):
        self.answers(lambda handler: send(handler, b"a valid bearer token is needed", 401))
        self.suffers("tabula: it refuses the token")

    def test_broken(self):
        self.answers(lambda handler: send(handler, b"", 500))
        self.suffers("tabula: it answers with 500")

    def test_closes_at_once(self):
        self.answers(lambda handler: handler.connection.close())
        self.suffers("tabula: ")

    def test_refuses_the_call(self):
        self.answers(ValueError("questions is missing"))
        self.suffers("tabula: it refuses recall: questions is missing")

    def test_fails_at_the_call(self):
        body = {"jsonrpc": "2.0", "id": 1, "error": {"code": -32603, "message": "the store failed"}}
        self.answers(lambda handler: send(handler, json.dumps(body).encode()))
        self.suffers("tabula: it fails at recall: the store failed")

    def test_nonsense(self):
        for body in (
            b"",
            b"<html>",
            b"null",
            b"[]",
            b'{"result":{}}',
            b'{"result":{"content":[{"text":5}]}}',
            b"\xff\xfe\x00",
            b"9" * 3_000_000,
        ):
            with self.subTest(body[:20]):
                self.transcript.write_text(BOUNDARY)
                (self.folder / "tabula_hook.log").unlink(missing_ok=True)
                self.answers(lambda handler, body=body: send(handler, body))
                self.suffers("tabula: ")

    def test_another_form_of_answer_is_no_ruling(self):
        self.answers("something about t-22223 and 0.99")
        self.assertEqual(self.message(), "")

    def test_a_huge_answer(self):
        self.answers(fenced(*(f"t-2222{c} 0.90 alpha | {'z' * 5000}" for c in "3456789" * 60)))
        shown = self.message()
        self.assertLess(len(shown), 10000)
        self.assertEqual([line[-4:] for line in shown.splitlines()[1:]], ["z..."] * 3)

    def test_no_settings(self):
        (self.folder / ".claude.json").unlink()
        self.assertEqual(
            self.message(),
            "tabula: it is not in the settings of Claude Code. So nothing of it is shown here; ask it yourself.",
        )
        (self.folder / ".claude.json").write_text("{")
        self.transcript.write_text(BOUNDARY)
        self.assertIn("nothing", self.message())

    def test_odd_texts(self):
        self.found = [("t-22223", 0.9, '\u202egrün \U0001f4a1 \u0000\u2028 "x" \\')]
        for prompt in (
            "\ud800 half a sign, and what now?",
            "\x00\x01\x02 zeros in the text of it",
            "\u202eright to left, and what now?",
            "a" * 5_000_000,
            "",
            " ",
            "\n" * 1000,
            "\U0001f4a1" * 5000,
        ):
            with self.subTest(ascii(prompt[:20])):
                self.transcript.write_text(BOUNDARY)
                shown = self.message(prompt)
                self.assertNotIn("failed", shown)
                self.assertNotIn("nothing of it", shown)

    def test_odd_input(self):
        for raw in (
            b"",
            b"{",
            b"null",
            b"[]",
            b"\xff\xff",
            b'{"hook_event_name": "Other"}',
            b'{"hook_event_name": "UserPromptSubmit"}',
        ):
            with self.subTest(raw):
                self.assertIsNotNone(
                    self.run_hook(
                        {"hook_event_name": json.loads(raw)["hook_event_name"] if b"_name" in raw else ""}, raw=raw
                    )
                )

    def test_odd_transcripts(self):
        self.found = [("t-22223", 0.9, "one")]
        for content in (
            b"",
            b'{"cut off in the mid',
            b"\xff\x00" * 1000,
            BOUNDARY.encode() * 3,
            b"x" * 9_000_000 + BOUNDARY.encode(),
        ):
            with self.subTest(content[:20]):
                self.transcript.write_bytes(content)
                self.assertIn("t-22223", self.message())
        self.transcript.unlink()
        self.assertIn("t-22223", self.message())

    def test_the_mark_across_a_seam_of_reading(self):
        for past in range(0, 60, 7):
            with self.subTest(past):
                self.found = [("t-22223", 0.9, "one")]
                before = b'{"old":"t-22223"}\n'
                self.transcript.write_bytes(before + BOUNDARY.encode() + b"x" * ((4 << 20) - past))
                self.assertIn("t-22223", self.message())

    def test_a_log_that_cannot_be_written(self):
        (self.folder / "tabula_hook.log").mkdir()
        self.answers(lambda handler: send(handler, b"", 500))
        self.assertIn("tabula: it answers with 500", self.message())


class Elsewhere(HookTest):
    """In Codex and Antigravity, with their own settings, transcripts and answers."""

    def run_in(self, program, event, *records):
        """What the agent is shown, after these records were added to the transcript."""
        entry = {"url": f"http://127.0.0.1:{self.tabula.port}/mcp", "headers": {"Authorization": "Bearer t"}}
        (self.folder / "config.toml").write_text(
            f'[mcp_servers.tabula]\nurl = "{entry["url"]}"\nhttp_headers = {{ Authorization = "Bearer t" }}\n'
        )
        config = self.folder / ".gemini" / "config"
        config.mkdir(parents=True, exist_ok=True)
        servers = {"tabula": {"serverUrl": entry["url"], "headers": entry["headers"]}}
        (config / "mcp_config.json").write_text(json.dumps({"mcpServers": servers}))
        self.write(*records)
        home = {"CODEX_HOME": str(self.folder), "USERPROFILE": str(self.folder), "HOME": str(self.folder)}
        done = subprocess.run(
            [sys.executable, "-I", "-S", "-c", START, str(HOOK), str(self.limit), program],
            input=json.dumps(event).encode(), capture_output=True, timeout=60, env={**os.environ, **home},
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )  # fmt: skip
        self.assertEqual((done.returncode, done.stderr), (0, b""))
        return json.loads(done.stdout) if done.stdout else ""

    def write(self, *records):
        with open(self.transcript, "a", encoding="utf-8") as file:
            file.writelines(json.dumps(record, separators=(",", ":")) + "\n" for record in records)

    def codex(self, name, *records, **more):
        event = {"hook_event_name": name, "transcript_path": str(self.transcript), **more}
        said = self.run_in("codex", event, *records)
        if not said:
            return ""
        said = said["hookSpecificOutput"]
        self.assertEqual(said["hookEventName"], name)
        self.write({"type": "response_item", "payload": {"content": [{"text": said["additionalContext"]}]}})
        return said["additionalContext"]

    def antigravity(self, *records):
        event = {"hookEventName": "PreInvocation", "transcriptPath": str(self.transcript)}
        said = self.run_in("antigravity", event, *records)
        if not said:
            return ""
        text = said["injectSteps"][0]["systemMessage"]["systemMessage"]
        self.write({"source": "SYSTEM_SDK", "type": "SYSTEM_MESSAGE", "content": f"by a hook:\n{text}\n</SYSTEM_MESSAGE>"})
        return text

    def test_a_memory_of_several_lines(self):
        user = {"type": "USER_INPUT", "content": "<USER_REQUEST>\nwho may light it?\n</USER_REQUEST>"}
        commit = {"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "git commit"}}]}
        done = {"type": "GENERIC", "status": "DONE", "content": "x"}
        for shown in (
            lambda: self.codex("UserPromptSubmit", prompt="who may light it?"),
            lambda: self.codex("PreToolUse", tool_name="Bash", tool_input={"command": "git commit"}),
            lambda: self.antigravity(user),
            lambda: self.antigravity(commit, done),
        ):
            self.found = [("t-22223", 0.9, LIST), ("t-22224", 0.8, LIST + "!")]
            self.transcript.write_text("")
            self.assertTrue(shown().endswith(f":\nt-22223 | {LIST}\nt-22224 | {LIST}!"))
            self.assertEqual(shown(), "", "it was read")
        # After a compaction the beginning is shown, and that is not the whole.
        self.texts = {"t-22223": (LIST, None)}
        read = {"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "mcp_tabula_read"}]}
        self.write(read, {**done, "content": f"t-22223 alpha\n{LIST}"})
        shown = self.antigravity({"type": "CHECKPOINT"}, {"type": "PLANNER_RESPONSE"})
        self.assertTrue(shown.endswith("\nt-22223 | The lamps are lit by these:"), shown)
        self.assertIn(LIST, self.antigravity(user))

    def test_codex_at_a_message_an_act_and_a_compaction(self):
        self.found = [(f"t-2222{c}", 0.9, f"the lamp {c}") for c in "3456"]
        self.texts = {"t-22223": ("the lamp 3", None), "t-22228": ("new", None)}
        self.assertIn("t-22225 | the lamp 5", self.codex("UserPromptSubmit", prompt="who may take the lamp?"))
        self.assertEqual(self.codex("PreToolUse", tool_name="Bash", tool_input={"command": "git status"}), "")
        shown = self.codex("PreToolUse", tool_name="Bash", tool_input={"command": "git branch -d lamp"}, agent_id="a7")
        self.assertEqual(shown.splitlines()[1:], ["t-22226 | the lamp 6"])
        self.codex("PreToolUse", tool_name="request_user_input_async", tool_input={"questions": [{"title": "The lamp?"}]})
        self.assertEqual(self.tabula.asked[-1][1]["questions"], ["The lamp?"])

        def call(tool, text, failed=False):
            result = {"content": [{"type": "text", "text": text}], "isError": failed}
            item = {"type": "McpToolCall", "server": "tabula", "tool": tool, "result": result}
            return {"type": "event_msg", "payload": {"item": {**item, "status": "failed" if failed else "completed"}}}

        shown = self.codex(
            "SessionStart", call("remember", "saved t-22228 alpha"), call("remember", "t-22229", failed=True),
            call("recall", "t-22223 0.80 alpha | the lamp 3"), {"type": "compacted", "payload": {}},
        )  # fmt: skip
        self.assertEqual(shown.splitlines()[1:], [
            "Ruled since the compaction before:", "t-22228 | new",
            "You had looked these up most often:", "t-22223 | the lamp 3",
        ])  # fmt: skip
        # What it was shown before the compaction it is shown again, but not what came after it.
        shown = self.codex("UserPromptSubmit", prompt="who may take the lamp?")
        self.assertEqual([line[:7] for line in shown.splitlines()[1:]], ["t-22224", "t-22225", "t-22226"])

    def test_antigravity_before_the_model_is_asked(self):
        def user(text):
            return {"type": "USER_INPUT", "content": f"<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x"}

        def answer(*calls):
            return {"type": "PLANNER_RESPONSE", "tool_calls": [{"name": name, "args": given} for name, given in calls]}

        def done(text, status="DONE"):
            return {"type": "GENERIC", "status": status, "content": text}

        self.found = [(f"t-2222{c}", 0.9, f"the lamp {c}") for c in "345"]
        self.texts = {"t-22223": ("the lamp 3", None), "t-22228": ("new", None)}
        self.assertIn("t-22225 | the lamp 5", self.antigravity(user("who may take the lamp?")))
        self.assertEqual(self.tabula.asked[-1][1]["questions"], ["who may take the lamp?"])
        lazy = {"ServerName": "tabula", "ToolName": "recall"}
        calls = answer(("mcp_tabula_remember", {}), ("mcp_tabula_change", {}), ("call_mcp_tool", lazy), ("read_file", {}))
        answers = done("saved t-22228 alpha"), done("t-22229", "ERROR"), done("t-22223 0.80 | the lamp 3"), done("t-22227")
        self.assertEqual(self.antigravity(calls, *answers), "", "nobody wrote anything")
        # The compaction in the middle of the work comes after the hook, so the model answers once before the next one.
        shown = self.antigravity({"type": "CHECKPOINT", "content": "# Resuming"}, answer(("read_file", {})), done("x"))
        self.assertEqual(shown.splitlines()[1:], [
            "Ruled since the compaction before:", "t-22228 | new",
            "You had looked these up most often:", "t-22223 | the lamp 3",
        ])  # fmt: skip
        self.assertEqual(self.antigravity(), "", "said once")
        message = "[Message] timestamp=1 sender=a priority=HIGH content=The lamp hangs\n</SYSTEM_MESSAGE>"
        self.antigravity(answer(), {"type": "SYSTEM_MESSAGE", "content": message})
        self.assertEqual(self.tabula.asked[-1][1]["questions"], ["The lamp hangs"])

    def test_antigravity_at_the_mere_notice_of_an_end(self):
        def message(content, sender="a1/task-7"):
            text = f"<SYSTEM_MESSAGE>\n[Message] timestamp=1 sender={sender} priority=HIGH content={content}\n</SYSTEM_MESSAGE>"
            return {"type": "SYSTEM_MESSAGE", "content": text}

        def user(text):
            return {"type": "USER_INPUT", "content": f"<USER_REQUEST>\n{text}\n</USER_REQUEST>"}

        answer = {"type": "PLANNER_RESPONSE", "tool_calls": []}
        ended = 'Task id "a1/task-7" finished with result:\nThe lamp hangs'
        for notice in (ended, ended.replace("finished", "was canceled")):
            self.assertEqual(self.antigravity(answer, message(notice)), "")
        self.assertEqual(self.tabula.asked, [])
        quoted = message(ended)["content"]
        for records, question in (
            ([message(ended), user("who may take it?")], "who may take it?"),
            ([user(quoted)], " ".join(quoted.replace("<SYSTEM_MESSAGE>", "").replace("</SYSTEM_MESSAGE>", "").split())),
            ([message(ended, sender="a2")], " ".join(ended.split())),
            ([message("Background command is still running after 30s: lamp")], "Background command is still running after 30s: lamp"),
        ):
            self.antigravity(answer, *records)
            self.assertEqual(self.tabula.asked[-1][1]["questions"][0], question)

    def test_antigravity_after_an_act(self):
        def ran(*commands, status="DONE"):
            calls = [{"name": "run_command", "args": {"CommandLine": command}} for command in commands]
            return {"type": "PLANNER_RESPONSE", "content": "", "tool_calls": calls}, *[
                {"type": "GENERIC", "status": status, "content": "x"} for _ in commands
            ]

        self.found = [(f"t-2222{c}", 0.9, f"the lamp {c}") for c in "3456789"]
        for command in ("git status", "ls"):
            self.assertEqual(self.antigravity(*ran(command)), "", command)
        self.assertEqual(self.antigravity(*ran("git commit -m lamp", status="ERROR")), "", "it was refused")
        self.assertEqual(self.tabula.asked, [])
        shown = self.antigravity(*ran("cd a; git commit -m lamp", "ls")).splitlines()
        self.assertEqual(shown[0], "You have just run this: git commit -m lamp")
        self.assertEqual([line[:7] for line in shown[2:]], ["t-22223", "t-22224", "t-22225"])
        self.assertEqual(self.tabula.asked[-1][1]["questions"], ["git commit -m lamp"])
        self.assertEqual(self.antigravity(), "", "said once")
        message = {"type": "USER_INPUT", "content": "<USER_REQUEST>\nwho may take the lamp?\n</USER_REQUEST>"}
        shown = self.antigravity(*ran("git push"), message).splitlines()
        self.assertEqual([shown[0], shown[4]], ["Rulings on this, in tabula:", "You have just run this: git push"])
        self.assertEqual([line[:7] for line in shown[1:4] + shown[6:]], ["t-22226", "t-22227", "t-22228", "t-22229"])
        self.tabula.close()
        shown = self.antigravity(*ran("git push"), message)
        self.assertEqual(shown.count("tabula: "), 1, "the failure is said once")

    def test_antigravity_refuses_a_change_that_no_main_agent_makes(self):
        own = self.folder / "brain" / "c1"
        own.mkdir(parents=True)

        def refused(tool, of="c1", root=None, server="tabula"):
            event = {"hookEventName": "PreToolUse", "artifactDirectoryPath": str(own), "conversationId": of}
            for call in ({"name": f"mcp_{server}_{tool}"}, {"name": "call_mcp_tool", "args": {"ServerName": server, "ToolName": tool}}):
                yield self.run_in("antigravity", {**event, "rootConversationId": root or of, "toolCall": call}) != ""

        self.assertEqual([*refused("remember", "c2")], [False, False], "the app keeps no history")
        (self.folder / "history.jsonl").write_text('{"display":"the lamp","conversationId":"c1"}\n')
        for tool in ("remember", "change", "forget", "link"):
            self.assertEqual([*refused(tool), *refused(tool, "c2"), *refused(tool, "c1", "c0")], [False] * 2 + [True] * 4, tool)
        self.assertEqual([*refused("recall", "c2"), *refused("remember", "c2", server="other")], [False] * 4)

    def test_the_message_floor_holds_in_codex_and_antigravity(self):
        self.found = [("t-22223", 0.36, "at floor"), ("t-22224", 0.35, "just below")]
        self.assertEqual(
            self.codex("UserPromptSubmit", prompt="who may take the lamp?").splitlines(),
            ["Rulings on this, in tabula:", "t-22223 | at floor"],
        )
        self.found = [("t-22224", 0.35, "just below")]
        self.assertEqual(self.codex("UserPromptSubmit", prompt="yes"), "")
        self.assertEqual(
            self.codex("PreToolUse", tool_name="Bash", tool_input={"command": "rm lamp"}).splitlines(),
            ["Rulings on this, in tabula:", "t-22224 | just below"],
        )
        self.transcript.write_text("")

        def user(text):
            return {"type": "USER_INPUT", "content": f"<USER_REQUEST>\n{text}\n</USER_REQUEST>"}

        self.found = [("t-22223", 0.36, "at floor"), ("t-22224", 0.35, "just below")]
        self.assertEqual(self.antigravity(user("who may take the lamp?")).splitlines(), ["Rulings on this, in tabula:", "t-22223 | at floor"])
        self.found = [("t-22224", 0.35, "just below")]
        self.assertEqual(self.antigravity({"type": "PLANNER_RESPONSE", "tool_calls": []}, user("yes")), "")
        commit = {"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "git commit"}}]}
        done = {"type": "GENERIC", "status": "DONE", "content": "x"}
        self.assertIn("t-22224 | just below", self.antigravity(commit, done))

    def test_down(self):
        self.tabula.close()
        self.assertIn("tabula: ", self.codex("UserPromptSubmit", prompt="who may take the lamp?"))
        self.assertEqual(self.codex("UserPromptSubmit", prompt="who may take the lamp?"), "", "said once")
        self.assertEqual(len(self.log()), 1)
        self.transcript.write_text("")
        written = {"type": "USER_INPUT", "content": "<USER_REQUEST>\nthe lamp?\n</USER_REQUEST>"}
        self.assertIn("tabula: ", self.antigravity(written))


if __name__ == "__main__":
    unittest.main()
