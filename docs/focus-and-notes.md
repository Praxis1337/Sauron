# Focus and Notes

> Back to [Documentation Index](README.md)

A timer, a task board and notes, all kept as plain Markdown files, so an Obsidian vault can hold them.

---

## 1. The files

- They are in one folder: `<vault>/Sauron/` when an Obsidian vault is connected, else Sauron's own `focus/` data folder. Sauron never writes outside it.
- Tasks live in one `Tasks.md`. Every other `.md` file is a note. The header of [`src/focus/mod.rs`](../src/focus/mod.rs) describes the format. What Sauron doesn't use in `Tasks.md` is kept as it was.
- A deleted note goes to the folder's `.trash`, where Obsidian keeps its own, and can be restored. Deleting takes two presses, and the second only counts half a second after the first, so a double-click never deletes anything.
- A new task without a title takes the first line of its description, or its first subtask, as one. Only a card with nothing in it goes when you leave it.
- A name being typed for a note or a folder is taken by going on to anything else, as with Enter. Esc drops it.
- A task unticked under **Done** in another app goes back to **To Do**.

## 2. When edits are saved

- 700 ms after the last edit, and at least every 5 seconds while typing goes on.
- Before Sauron quits or restarts for an update (`focus_flush_now`). When that save fails, **Turn off** and **Update** say why instead of going on; a second press goes on without it, except on Dev, whose updates wait until it's saved.
- When the session ends first, by a hook that runs on its own thread as Sauron is stopped from outside ([`unsaved.rs`](../src/app/update/focus/unsaved.rs)). Once it has run, the window saves nothing more.

## 3. Files changed in another app

- Each file remembers what it held when it was read (`Revision`), and that is compared before every save. A file changed elsewhere is never written over: Sauron's edits go to `Name (Sauron conflict).md` beside it, the other version is loaded, and Focus says so.
- When nothing here waits to be saved, files changed elsewhere are read again by themselves.
- While `Tasks.md` can't be read, task editing is paused. Edits that were waiting go to a conflict copy, never over the file.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/focus/`](../src/focus/) | The files: tasks (`tasks.rs`), notes and folders (`notes.rs`), links between notes (`links.rs`), the trash (`trash.rs`), and safe reading and saving (`files.rs`) |
| [`src/app/focus.rs`](../src/app/focus.rs) | What's on screen: the timer, the tasks and notes loaded, and what's open |
| [`src/app/focus_graph.rs`](../src/app/focus_graph.rs) | The layout of the notes graph |
| [`src/app/update/focus/`](../src/app/update/focus/) | The messages: loading and the tick (`mod.rs`), saving (`saving.rs`), what the hook writes (`unsaved.rs`), the timer (`timer.rs`), the task board (`tasks.rs`), the notes (`notes.rs`) and naming one in the list (`naming.rs`) |
| [`src/app/view/focus.rs`](../src/app/view/focus.rs) | The Focus page |
| [`src/focus/tests.rs`](../src/focus/tests.rs) | Tests of the files |
| [`focus_saving.rs`](../src/app/tests/focus_saving.rs), [`focus_naming.rs`](../src/app/tests/focus_naming.rs), [`focus_notes.rs`](../src/app/tests/focus_notes.rs), [`tasks_md.rs`](../src/app/tests/tasks_md.rs) | Tests of the app: saving, naming, the board and notes, and `Tasks.md` |
