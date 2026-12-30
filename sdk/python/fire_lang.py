"""Use the Fire language from Python, and give it to any AI model as tools.

    from fire_lang import Fire

    with Fire() as fire:
        print(fire.run('fn main() { print("hello") }').text)

        tools = fire.tools("claude")            # or "openai", which most other models also use
        result = fire.call(name, arguments)     # when the model asks for a tool

Needs Python 3.9 or later and nothing else. It starts `fire mcp` and talks to it.
"""

import json
import os
import shutil
import subprocess
import threading
from pathlib import Path
from typing import NamedTuple, Optional, Union


class Result(NamedTuple):
    ok: bool
    text: str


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
        """The tools in the form that the API of a model wants."""
        if style == "claude":
            return [{"name": t["name"], "description": t["description"], "input_schema": t["inputSchema"]}
                    for t in self._tools]
        if style == "openai":
            return [{"type": "function", "function": {"name": t["name"], "description": t["description"],
                                                      "parameters": t["inputSchema"]}} for t in self._tools]
        raise ValueError('the style must be "claude" or "openai"')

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

    def guide(self) -> str:
        return self.call("fire_guide").text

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
