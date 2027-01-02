# K++ docs

Install one file, write a program and run it. Every command is on this page, and the language and its libraries have pages of their own.

## Install

K++ is one program, and it needs nothing else. On Windows, this gets it and puts it in your `PATH`, so that `kpp` works in every folder. Paste it into PowerShell:

```terminal
mkdir -Force "$HOME\kpp"
curl.exe -fL -o "$HOME\kpp\kpp.exe" https://github.com/Fortifind-Company/kpp/releases/latest/download/kpp.exe
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path", "User") + ";$HOME\kpp", "User")
```

Then open a new terminal, because the old one doesn't know the new `PATH` yet, and see if it is there:

```terminal
kpp version
```

For a newer version, run the second line again. If you like it better without the `PATH`, [download kpp.exe](https://github.com/Fortifind-Company/kpp/releases/latest/download/kpp.exe), open a terminal in its folder and write `.\kpp` wherever these pages say `kpp`. Windows may warn you about a file from the browser, because it isn't signed yet.

On Linux, with a processor by Intel or AMD, paste this into a terminal:

```terminal
mkdir -p ~/.local/bin
curl -L https://github.com/Fortifind-Company/kpp/releases/latest/download/kpp-linux-x64.tar.gz | tar xz --strip-components=1 -C ~/.local/bin kpp-linux-x64/kpp
```

If `kpp` isn't found afterwards, sign in again, so that the new folder gets into your `PATH`. K++ has not been tried on a Mac.

## Your first program

Save this as `hello.kpp`. The last part is a test, and it lives next to the code.

```hello.kpp
fn greet(name: str) -> str { "Hello ${name}!" }

fn main() {
    print(greet("Ada"))
}

test "greets" { assert greet("Bo") == "Hello Bo!" }
```

Run it. There is no project to set up and no build to wait for.

```terminal
kpp run hello.kpp
```

```output
Hello Ada!
```

What comes next: [the language](language/) on one page, or [what comes with K++](libraries/).

## The prompt

Write `kpp` alone to try things out. It shows the value of what you type, and its type.

```prompt
kpp> let xs = [3, 1, 2]
kpp> xs.sort()
[1, 2, 3]: [int]
kpp> fn twice(n: int) -> int { n * 2 }
kpp> xs.map(twice)
[6, 2, 4]: [int]
kpp> "${xs.len()} numbers"
"3 numbers": str
kpp> :quit
```

Unfinished code goes on in the next line, and an empty line gives up on it. `:reset` forgets everything, `:help` explains, and `:quit` leaves.

## Commands

`<file>` is a program such as `hello.kpp`. What is in `[ ]` can be left out.

### kpp run

Checks a program and runs its `main`. If the check finds a mistake, nothing runs.

```usage
kpp run <file> [args]
```

```add.kpp
fn main() needs { Env } {
    let numbers = Env.args().map(text => parse_int(text) ?? 0)
    print(numbers.fold(0, (sum, n) => sum + n))
}
```

```terminal
kpp run add.kpp 3 4 5
```

```output
12
```

Everything after the file goes to the program. For options such as `--loud` there is the library [terminal](terminal/).

### kpp check

Finds the mistakes in a program without running it, all of them at once, and says what to write instead.

```usage
kpp check <file>
```

```oops.kpp
fn main() {
    let names = ["Ada", "Bo"]
    for name in names { print("Hello ${nam}!") }
    print(names.size())
}
```

```terminal
kpp check oops.kpp
```

```output
error: unknown name `nam`
 --> oops.kpp:3:40
  |
3 |     for name in names { print("Hello ${nam}!") }
  |                                        ^^^
  = help: did you mean `name`?

error: `[str]` has no method `size`
 --> oops.kpp:4:17
  |
4 |     print(names.size())
  |                 ^^^^
  = help: write `x.len()`
```

### kpp test

Runs the tests in a file, or only those with some text in their name. If one fails, you see both sides.

```usage
kpp test <file> [text]
```

```half.kpp
fn half(n: int) -> int { n / 3 }

test "nothing stays nothing" { assert half(0) == 0 }
test "halves" { assert half(8) == 4 }
```

```terminal
kpp test half.kpp
```

```output
ok      nothing stays nothing
FAILED  halves
error: assertion failed: 2 == 4
 --> half.kpp:4:17
  |
4 | test "halves" { assert half(8) == 4 }
  |                 ^^^^^^^^^^^^^^^^^^^

1 passed, 1 failed
```

To run only the first one, write `kpp test half.kpp nothing`. Tests can also have made-up values, and files that only exist in memory: see [tests](tests/) and [services](services/).

### kpp new

Writes a whole program to start with into a new file: a website for a product, an app with numbers and a chart, settings, or an editor for texts.

```usage
kpp new [landing | dashboard | settings | editor] [file]
```

```terminal
kpp new dashboard shop.kpp
```

Without a kind it says what each one is for. It never writes over a file that is there.

### kpp build

Makes a program that runs on computers without K++, for the system that it is made on. Without a name it is called like the file.

```usage
kpp build <file> [app]
```

```terminal
kpp build hello.kpp
```

```output
made hello.exe
```

`kpp build hello.kpp greeter` makes `greeter.exe`. The files that your program imports are inside, and so is K++, which is why an app has about 15 MB. `hello.png` next to `hello.kpp` becomes the icon of the app. A program with a [window](desktop/) becomes an app without a console. Pictures and other files that it reads while it runs aren't inside, so give them along.

### kpp guide

The language on two pages, in the terminal. A topic tells more, and any other word finds the places that explain it.

```usage
kpp guide [topic]
```

```terminal
# a topic
kpp guide dates

# a word
kpp guide sort_by

# everything
kpp guide all
```

It is short because AI models read it too. These pages have the same text.

### kpp mcp

Lets AI apps such as Claude, Codex and Cursor learn, check, run and test K++ code. The app starts it, not you. Run it by hand to see what to copy into which app, with the right path filled in.

```usage
kpp mcp [--allow services]
```

```terminal
# shows how to connect
kpp mcp

# for Claude Code, if kpp is in your PATH
claude mcp add kpp -- kpp mcp
```

Programs from the AI can't use your files, the web or your environment variables. You can allow it: end the command with `--allow` and the services, as in `kpp mcp --allow Fs,Http`.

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

There are also packages for Python and JavaScript that [put these tools into your own app](https://github.com/Fortifind-Company/kpp/blob/main/sdk/README.md).

### kpp setup

Tells Windows what `.kpp` files are. They get the K++ icon and the name "K++ program", and a double click opens them in your editor. To run one, click it with the right button and choose **Run with K++**. Windows 11 has that under **Show more options**.

```usage
kpp setup [remove]
```

It changes only the settings of your user, and `kpp setup remove` takes them back. Run it again after you move `kpp.exe`.

### kpp licenses

Shows the license of K++, which is MIT, and those of the packages inside. An app that you made with `kpp build` shows them with `--kpp-licenses`.

```usage
kpp licenses
```

### kpp help

`kpp help` lists the commands, and `kpp version` says which version you have.

## VS Code

The extension for VS Code also works in the editors made from it, such as Cursor, Windsurf and Antigravity. It gives K++ code its colors, shows the mistakes that `kpp check` finds when you open or save a file, and adds a button that runs the program.

In VS Code, press `Ctrl+Shift+X`, search for `kpplang` and install [K++ (kpplang)](https://marketplace.visualstudio.com/items?itemName=fortifind-company.kpp-language). VS Code keeps it up to date.

If another editor doesn't find it, [download kpp.vsix](https://github.com/Fortifind-Company/kpp/releases/latest/download/kpp.vsix), press `Ctrl+Shift+P`, choose **Extensions: Install from VSIX...** and take that file.

It finds K++ in your `PATH`, in the folder that this page uses, or where you have run `kpp setup`. If it is somewhere else, write the place into the setting `kpp.path`.

## Exit codes

Scripts can see from the number that a command ends with if it worked.

| Code | Meaning |
|---|---|
| `0` | It worked. |
| `1` | A mistake in the program, a failed test, an error while it ran, or a file that can't be read. |
| `2` | The command itself was wrong, and K++ shows how to write it. |

A program ends with 1 by itself after an error, or when it calls `panic("why")`.

## Environment variables

K++ needs none of these. They change what it finds by itself.

| Variable | What it does |
|---|---|
| `KPP_BROWSER` | The browser that shows windows, as the path of its `.exe`. Otherwise K++ takes Edge, or Chrome. |
| `ANTHROPIC_API_KEY` | The key for `Claude(model)`: see [AI models](ai/). Never write a key into a program. |
| `VIRTUAL_ENV` | The Python environment that `import "python"` uses. Python sets it when you activate one. |
| `KPP` | Where the packages for Python and JavaScript find `kpp.exe`. |

## Tests on GitHub

This file makes GitHub check and test a program after every push. Put your own file in place of `main.kpp`.

```.github/workflows/test.yml
on: push

jobs:
  test:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v7
      - run: curl.exe -fsSL -o kpp.exe https://github.com/Fortifind-Company/kpp/releases/latest/download/kpp.exe
      - run: .\kpp.exe check main.kpp
      - run: .\kpp.exe test main.kpp
```

It always takes the newest K++. To stay with one, write `releases/download/v0.10.0/kpp.exe` in the address.
