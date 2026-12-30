# Let AI models use Fire

There are two ways. Both give the model four tools: `fire_guide` (learn the language), `fire_check`,
`fire_run` and `fire_test`.

## 1. Connect an AI app

Works with apps that can start a program on this computer as an MCP server, such as Claude Desktop, Claude Code,
Cursor, VS Code, Codex and Gemini CLI. Run this to see what to copy, with the right path filled in:

```
fire mcp
```

For Claude Code it is one command:

```
claude mcp add fire -- "D:\Fire\bin\fire.exe" mcp
```

Most other apps have a file or a settings page for MCP servers that takes this:

```json
{ "mcpServers": { "fire": { "command": "D:\\Fire\\bin\\fire.exe", "args": ["mcp"] } } }
```

The ChatGPT website can't start programs on your computer, so it can't connect this way.

## 2. Build it into your own app

The SDKs start `fire mcp` themselves and have nothing to install. They look for Fire in `FIRE` (an environment
variable with the path of `fire.exe`), then in the `bin` folder of this project, then in the `PATH`.

- Python: [python/fire_lang.py](python/fire_lang.py)
- JavaScript: [javascript/fire-lang.mjs](javascript/fire-lang.mjs)

```python
from fire_lang import Fire

with Fire() as fire:
    print(fire.run('fn main() { print("hello") }').text)
```

```js
import { Fire } from './fire-lang.mjs';

const fire = await Fire.start();
console.log((await fire.run('fn main() { print("hello") }')).text);
fire.close();
```

### With Claude

```python
import anthropic
from fire_lang import Fire

client = anthropic.Anthropic()  # uses ANTHROPIC_API_KEY, or the sign-in from `ant auth login`
messages = [{"role": "user", "content": "Write a Fire program that prints the first 20 primes, and run it."}]

with Fire() as fire:
    while True:
        reply = client.beta.messages.create(
            model="claude-opus-5-6",
            max_tokens=16000,
            betas=["server-side-fallback-2026-07-01"],
            fallbacks="default",  # another Claude model answers if this one declines
            tools=fire.tools("claude"),
            messages=messages,
        )
        messages.append({"role": "assistant", "content": reply.content})
        if reply.stop_reason != "tool_use":
            break
        results = []
        for block in reply.content:
            if block.type == "tool_use":
                ok, text = fire.call(block.name, block.input)
                results.append({"type": "tool_result", "tool_use_id": block.id, "content": text, "is_error": not ok})
        messages.append({"role": "user", "content": results})

print("".join(block.text for block in reply.content if block.type == "text"))
```

### With other models

Most have an API in the style of OpenAI's Chat Completions. Give `OpenAI(...)` the address and key of the provider.

```python
from fire_lang import Fire
from openai import OpenAI

client = OpenAI()
messages = [{"role": "user", "content": "Write a Fire program that prints the first 20 primes, and run it."}]

with Fire() as fire:
    while True:
        reply = client.chat.completions.create(
            model="the-model-you-use", tools=fire.tools("openai"), messages=messages
        ).choices[0].message
        messages.append(reply)
        if not reply.tool_calls:
            break
        for call in reply.tool_calls:
            text = fire.call(call.function.name, call.function.arguments).text
            messages.append({"role": "tool", "tool_call_id": call.id, "content": text})

print(reply.content)
```

## What the model's programs can do

Each program runs on its own and is stopped after 10 seconds (the model can ask for up to 60), 1 GB of memory or
100 KB of output. It can print, read the clock and make random numbers. It can't use your files, websites or
environment variables, and it can't start other programs.

If you want to allow some of that, say so when you connect: `fire mcp --allow Fs,Http,Env`, or `Fire(allow="Fs")` in
Python and `Fire.start({ allow: 'Fs' })` in JavaScript. `Fs` means every file that you can open yourself, and
`Process` every program that you can start, so only allow them for a model and a task you trust. `Net` is for
connections to other computers.
