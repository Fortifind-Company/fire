"""Use the Fire language from Python, and give it to any AI model as tools.

    from fire_lang import Fire

    with Fire() as fire:
        print(fire.run('fn main() { print("hello") }').text)

        tools = fire.tools("claude")            # or "openai", which most other models also use
        result = fire.call(name, arguments)     # when the model asks for a tool

        program = fire.write(task, ask)         # with a model that can't use tools

Needs Python 3.9 or later and nothing else. It starts `fire mcp` and talks to it.
"""

import json
import os
import re
import shutil
import subprocess
import threading
from pathlib import Path
from typing import Callable, NamedTuple, Optional, Union


class Result(NamedTuple):
    ok: bool
    text: str


class Program(NamedTuple):
    ok: bool
    code: str
    text: str
    """What it printed, or what is wrong with it."""


def _code_in(answer: str) -> str:
    """The longest block of code in an answer, or all of it when there is none."""
    answer = re.sub(r"<think>.*?</think>", "", answer, flags=re.S)
    blocks = re.findall(r"```[^\n]*\n(.*?)(?:```|\Z)", answer, flags=re.S)
    return max(blocks, key=len, default=answer).strip()


def _find() -> str:
    name = "fire.exe" if os.name == "nt" else "fire"
    near = Path(__file__).resolve().parents[2] / "bin" / name
    found = os.environ.get("FIRE") or (str(near) if near.exists() else shutil.which("fire"))
    if not found:
        raise FileNotFoundError("can't find fire: set the environment variable FIRE to where it is")
    return found


class Fire:
    def __init__(self, command: Optional[str] = None, allow: str = ""):
        """`allow` lets programs use more than printing, for example "Fs,Http,Env"."""
        args = [command or _find(), "mcp"] + (["--allow", allow] if allow else [])
        self._process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8")
        self._lock = threading.Lock()
        self._id = 0
        try:
            self._ask("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                     "clientInfo": {"name": "fire_lang", "version": "0.1.0"}})
            self._tools = self._ask("tools/list", {})["tools"]
        except BaseException:
            self.close()
            raise

    def _ask(self, method: str, params: dict) -> dict:
        with self._lock:
            self._id += 1
            message = {"jsonrpc": "2.0", "id": self._id, "method": method, "params": params}
            try:
                self._process.stdin.write(json.dumps(message) + "\n")
                self._process.stdin.flush()
            except OSError:
                raise RuntimeError("fire has stopped") from None
            for line in self._process.stdout:
                answer = json.loads(line)
                # Others are answers that nobody waited for, after an interrupt.
                if answer.get("id") == self._id:
                    if "error" in answer:
                        raise ValueError(answer["error"]["message"])
                    return answer["result"]
            raise RuntimeError("fire has stopped")

    def tools(self, style: str = "claude") -> list:
        """The tools in the form that the API of a model wants: "claude", "openai" for Chat Completions, which
        most companies and local programs understand, or "responses" for OpenAI's Responses API."""
        if style == "claude":
            return [{"name": t["name"], "description": t["description"], "input_schema": t["inputSchema"]}
                    for t in self._tools]
        if style == "responses":
            return [{"type": "function", "name": t["name"], "description": t["description"],
                     "parameters": t["inputSchema"]} for t in self._tools]
        if style == "openai":
            return [{"type": "function", "function": {"name": t["name"], "description": t["description"],
                                                      "parameters": t["inputSchema"]}} for t in self._tools]
        raise ValueError('the style must be "claude", "openai" or "responses"')

    def call(self, name: str, arguments: Union[dict, str, None] = None) -> Result:
        """Does what a model asked for. Some APIs give the arguments as a text, which works too."""
        if isinstance(arguments, str):
            try:
                arguments = json.loads(arguments or "{}")
            except ValueError as e:
                return Result(False, f"error: the arguments aren't valid JSON: {e}")
        try:
            result = self._ask("tools/call", {"name": name, "arguments": arguments or {}})
        except ValueError as e:
            return Result(False, f"error: {e}")
        return Result(not result["isError"], "\n".join(c["text"] for c in result["content"]))

    def write(self, task: str, ask: Callable[[list], str], check: Optional[Callable[[str], Optional[str]]] = None,
              tries: int = 5, **more) -> Program:
        """Lets any model write a program, also one that can't use tools: it gets the guide, and then its
        mistakes until the program runs.

        `ask` gets messages like {"role": "user", "content": "..."} and returns the answer of the model.
        `check` gets what the program printed and returns what is wrong with that, or None.
        `more` can be `input`, `files` and `seconds`, as in `run`."""
        rules = "Write whole programs with a `main` function. Answer with only the program, in one ```fire block."
        start = [{"role": "system", "content": f"{self.guide()}\n\n{rules}"}, {"role": "user", "content": task}]
        messages, code, wrong = start, "", "no tries"
        for _ in range(tries):
            code = _code_in(ask(messages))
            ok, text = self.run(code, **more)
            wrong = None if ok else text
            if ok and check:
                why = check(text)
                wrong = why and f"The program printed:\n{text[:2000]}\n{why}"
            if not wrong:
                return Program(True, code, text)
            # Only the last try, because small models have little room.
            messages = start + [
                {"role": "assistant", "content": f"```fire\n{code}\n```"},
                {"role": "user", "content": f"{wrong[:4000]}\n\nCorrect this, and answer with the whole program."},
            ]
        return Program(False, code, wrong)

    def guide(self, topic: str = "") -> str:
        """The basics, or a topic such as "web", or where a word such as "sort_by" is explained."""
        return self.call("fire_guide", {"topic": topic}).text

    def check(self, code: str, **more) -> Result:
        return self.call("fire_check", {"code": code, **more})

    def run(self, code: str, **more) -> Result:
        """`more` can be `input`, `files` and `seconds`."""
        return self.call("fire_run", {"code": code, **more})

    def test(self, code: str, **more) -> Result:
        """`more` can be `filter`, `files` and `seconds`."""
        return self.call("fire_test", {"code": code, **more})

    def close(self) -> None:
        try:
            self._process.stdin.close()
        except OSError:
            pass
        self._process.wait()
        self._process.stdout.close()

    def __enter__(self) -> "Fire":
        return self

    def __exit__(self, *_) -> None:
        self.close()
