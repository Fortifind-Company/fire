# Fire docs

Install one file, write a program and run it. Every command is on this page, and the language and its libraries have pages of their own.

## Install

Fire is one program, and it needs nothing else. On Windows, this gets it and puts it in your `PATH`, so that `fire` works in every folder. Paste it into PowerShell:

```terminal
mkdir -Force "$HOME\fire"
curl.exe -fL -o "$HOME\fire\fire.exe" https://github.com/Fortifind-Company/fire/releases/latest/download/fire.exe
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path", "User") + ";$HOME\fire", "User")
```

Then open a new terminal, because the old one doesn't know the new `PATH` yet, and see if it is there:

```terminal
fire version
```

For a newer version, run the second line again. If you like it better without the `PATH`, [download fire.exe](https://github.com/Fortifind-Company/fire/releases/latest/download/fire.exe), open a terminal in its folder and write `.\fire` wherever these pages say `fire`. Windows may warn you about a file from the browser, because it isn't signed yet.

On Linux, with a processor by Intel or AMD, paste this into a terminal:

```terminal
mkdir -p ~/.local/bin
curl -L https://github.com/Fortifind-Company/fire/releases/latest/download/fire-linux-x64.tar.gz | tar xz --strip-components=1 -C ~/.local/bin fire-linux-x64/fire
```

If `fire` isn't found afterwards, sign in again, so that the new folder gets into your `PATH`. Fire has not been tried on a Mac.

## Your first program

Save this as `hello.fire`. The last part is a test, and it lives next to the code.

```hello.fire
fn greet(name: str) -> str { "Hello ${name}!" }

fn main() {
    print(greet("Ada"))
}

test "greets" { assert greet("Bo") == "Hello Bo!" }
```

Run it. There is no project to set up and no build to wait for.

```terminal
fire run hello.fire
```

```output
Hello Ada!
```

What comes next: [the language](language/) on one page, or [what comes with Fire](libraries/).

## The prompt

Write `fire` alone to try things out. It shows the value of what you type, and its type.

```prompt
fire> let xs = [3, 1, 2]
fire> xs.sort()
[1, 2, 3]: [int]
fire> fn twice(n: int) -> int { n * 2 }
fire> xs.map(twice)
[6, 2, 4]: [int]
fire> "${xs.len()} numbers"
"3 numbers": str
fire> :quit
```

Unfinished code goes on in the next line, and an empty line gives up on it. `:reset` forgets everything, `:help` explains, and `:quit` leaves.

## Commands

`<file>` is a program such as `hello.fire`. What is in `[ ]` can be left out.

### fire run

Checks a program and runs its `main`. If the check finds a mistake, nothing runs.

```usage
fire run <file> [args]
```

```add.fire
fn main() needs { Env } {
    let numbers = Env.args().map(text => parse_int(text) ?? 0)
    print(numbers.fold(0, (sum, n) => sum + n))
}
```

```terminal
fire run add.fire 3 4 5
```

```output
12
```

Everything after the file goes to the program. For options such as `--loud` there is the library [terminal](terminal/).

### fire check

Finds the mistakes in a program without running it, all of them at once, and says what to write instead.

```usage
fire check <file>
```

```oops.fire
fn main() {
    let names = ["Ada", "Bo"]
    for name in names { print("Hello ${nam}!") }
    print(names.size())
}
```

```terminal
fire check oops.fire
```

```output
error: unknown name `nam`
 --> oops.fire:3:40
  |
3 |     for name in names { print("Hello ${nam}!") }
  |                                        ^^^
  = help: did you mean `name`?

error: `[str]` has no method `size`
 --> oops.fire:4:17
  |
4 |     print(names.size())
  |                 ^^^^
  = help: write `x.len()`
```

### fire test

Runs the tests in a file, or only those with some text in their name. If one fails, you see both sides.

```usage
fire test <file> [text]
```

```half.fire
fn half(n: int) -> int { n / 3 }

test "nothing stays nothing" { assert half(0) == 0 }
test "halves" { assert half(8) == 4 }
```

```terminal
fire test half.fire
```

```output
ok      nothing stays nothing
FAILED  halves
error: assertion failed: 2 == 4
 --> half.fire:4:17
  |
4 | test "halves" { assert half(8) == 4 }
  |                 ^^^^^^^^^^^^^^^^^^^

1 passed, 1 failed
```

To run only the first one, write `fire test half.fire nothing`. Tests can also have made-up values, and files that only exist in memory: see [tests](tests/) and [services](services/).

### fire new

Writes a whole program to start with into a new file: a website for a product, an app with numbers and a chart, settings, or an editor for texts.

```usage
fire new [landing | dashboard | settings | editor] [file]
```

```terminal
fire new dashboard shop.fire
```

Without a kind it says what each one is for. It never writes over a file that is there.

### fire build

Makes a program that runs on computers without Fire, for the system that it is made on. Without a name it is called like the file.

```usage
fire build <file> [app]
```

```terminal
fire build hello.fire
```

```output
made hello.exe
```

`fire build hello.fire greeter` makes `greeter.exe`. The files that your program imports are inside, and so is Fire, which is why an app has about 15 MB. `hello.png` next to `hello.fire` becomes the icon of the app. A program with a [window](desktop/) becomes an app without a console. Pictures and other files that it reads while it runs aren't inside, so give them along.

### fire guide

The language on two pages, in the terminal. A topic tells more, and any other word finds the places that explain it.

```usage
fire guide [topic]
```

```terminal
# a topic
fire guide dates

# a word
fire guide sort_by

# everything
fire guide all
```

It is short because AI models read it too. These pages have the same text.

### fire mcp

Lets AI apps such as Claude, Codex and Cursor learn, check, run and test Fire code. The app starts it, not you. Run it by hand to see what to copy into which app, with the right path filled in.

```usage
fire mcp [--allow services]
```

```terminal
# shows how to connect
fire mcp

# for Claude Code, if fire is in your PATH
claude mcp add fire -- fire mcp
```

Programs from the AI can't use your files, the web or your environment variables. You can allow it: end the command with `--allow` and the services, as in `fire mcp --allow Fs,Http`.

| Name | What it allows |
|---|---|
| `Fs` | reading and changing files |
| `Env` | reading environment variables, which may have passwords in them |
| `Http` | loading pages and sending requests |
| `Net` | connections of any kind |
| `Server` | answering requests on this computer |
| `Window` | opening windows |
| `Process` | starting other programs |
| `C` | calling libraries in other languages |

There are also packages for Python and JavaScript that [put these tools into your own app](https://github.com/Fortifind-Company/fire/blob/main/sdk/README.md).

### fire setup

Tells Windows what `.fire` files are. They get the Fire icon and the name "Fire program", and a double click opens them in your editor. To run one, click it with the right button and choose **Run with Fire**. Windows 11 has that under **Show more options**.

```usage
fire setup [remove]
```

It changes only the settings of your user, and `fire setup remove` takes them back. Run it again after you move `fire.exe`.

### fire licenses

Shows the license of Fire, which is MIT, and those of the packages inside. An app that you made with `fire build` shows them with `--fire-licenses`.

```usage
fire licenses
```

### fire help

`fire help` lists the commands, and `fire version` says which version you have.

## VS Code

The extension for VS Code also works in the editors made from it, such as Cursor, Windsurf and Antigravity. It gives Fire code its colors, shows the mistakes that `fire check` finds when you open or save a file, and adds a button that runs the program.

[Download fire.vsix](https://github.com/Fortifind-Company/fire/releases/latest/download/fire.vsix). In the editor, press `Ctrl+Shift+P`, choose **Extensions: Install from VSIX...** and take that file.

It finds Fire in your `PATH`, in the folder that this page uses, or where you have run `fire setup`. If it is somewhere else, write the place into the setting `fire.path`.

## Exit codes

Scripts can see from the number that a command ends with if it worked.

| Code | Meaning |
|---|---|
| `0` | It worked. |
| `1` | A mistake in the program, a failed test, an error while it ran, or a file that can't be read. |
| `2` | The command itself was wrong, and Fire shows how to write it. |

A program ends with 1 by itself after an error, or when it calls `panic("why")`.

## Environment variables

Fire needs none of these. They change what it finds by itself.

| Variable | What it does |
|---|---|
| `FIRE_BROWSER` | The browser that shows windows, as the path of its `.exe`. Otherwise Fire takes Edge, or Chrome. |
| `ANTHROPIC_API_KEY` | The key for `Claude(model)`: see [AI models](ai/). Never write a key into a program. |
| `VIRTUAL_ENV` | The Python environment that `import "python"` uses. Python sets it when you activate one. |
| `FIRE` | Where the packages for Python and JavaScript find `fire.exe`. |

## Tests on GitHub

This file makes GitHub check and test a program after every push. Put your own file in place of `main.fire`.

```.github/workflows/test.yml
on: push

jobs:
  test:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v7
      - run: curl.exe -fsSL -o fire.exe https://github.com/Fortifind-Company/fire/releases/latest/download/fire.exe
      - run: .\fire.exe check main.fire
      - run: .\fire.exe test main.fire
```

It always takes the newest Fire. To stay with one, write `releases/download/v0.9.0/fire.exe` in the address.
