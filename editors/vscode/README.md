# Fire Language

[Fire](https://fortifind-company.github.io/fire/) is a small, fast programming language for Windows and Linux. One program makes websites, desktop apps, databases and models that learn.

```
fn greet(name: str) -> str { "Hello ${name}!" }

fn main() {
    print(greet("Ada"))
}

test "greets" { assert greet("Bo") == "Hello Bo!" }
```

With this extension, your editor knows `.fire` files:

- **Colors** for the code, also inside `"${...}"`, and the Fire icon for the files.
- **Mistakes**, with what to write instead, each time you open or save a file.
- **A run button** at the top right, and **Fire: Run Tests** in the menu next to it.

It works in VS Code and in the editors made from it, such as Cursor, Windsurf, Antigravity and Kiro.

## Get Fire

The colors work right away. To find mistakes and run programs, the extension needs Fire itself, which is one file: [the docs](https://fortifind-company.github.io/fire/docs/) show how to get it.

The extension looks for it in your `PATH`, in the folder that the docs use, and where you have run `fire setup`. For any other place there is the setting `fire.path`.

Programs are only checked and run in folders that you trust.

## Not there yet

It doesn't complete names while you type, and there is no debugger. Fire doesn't run on Macs yet, so `.fire` files only have colors there.

Something is wrong? [Tell us on GitHub](https://github.com/Fortifind-Company/fire/issues).
