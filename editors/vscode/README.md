# Fire for VS Code

[Fire](https://fortifind-company.github.io/fire/) is a small, fast programming language. With this extension, VS Code and the editors made from it, such as Cursor, Windsurf and Antigravity, know `.fire` files:

- Colors for the code, also inside `"${...}"`, and the Fire icon for the files.
- The mistakes that `fire check` finds, with what to write instead, each time you open or save a file.
- A button at the top right that runs the program, and **Fire: Run Tests** in the menu next to it.

It needs `fire.exe`, which [the docs](https://fortifind-company.github.io/fire/docs/) show how to get. It finds it in your `PATH`, or where you have run `fire setup`. For any other place there is the setting `fire.path`.
