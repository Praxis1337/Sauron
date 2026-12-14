---
description: Sort raw bug reports (pasted texts, chat messages, notes) into the organized list in BUGS.md
argument-hint: <paste one or more raw bug reports>
---

You are triaging bug reports for **Sauron** (Rust desktop app for GNOME). The user pastes raw text: chat messages, screenshots' captions, notes from testers, half-sentences, often several bugs mixed together, sometimes in Darija/French/English. Your job is to turn them into a clean, deduplicated list in `BUGS.md` at the repo root.

Raw reports:

$ARGUMENTS

## What to do

1. **Read `BUGS.md`** first (create it with the layout below if it does not exist). Every new report gets merged into what is already there.
2. **Split** each pasted text into separate bugs. One problem = one entry, even if one message mentions five.
3. **Deduplicate.** If a report describes a bug already in the file, do not add a new entry: add the new detail to the existing one and bump its `Reports` count. When two entries turn out to be the same bug, merge them.
4. **Place** each bug under its area. Use these areas (add a new one only if nothing fits):
   - Island & notifications (top-bar pill, cards, banners, DND)
   - Log time & Attendo (timer, week card, period day, hours, goals)
   - Desktop clock
   - Face unlock & unlock methods
   - Keyring & logins
   - Vault (encrypted files, browsers/Chromium vaults, recovery, trash)
   - Notes & tasks
   - Eye comfort & focus
   - Screenshots, share, phone & devices
   - Privacy / network watch
   - UI & sidebar (popups, blur, theme, command palette, dock setting, small displays)
   - Install, updates & startup
   - Other / unclear
5. **Rate severity**:
   - **P0 crash / data loss**: app crashes, freezes, loses or corrupts data, security hole
   - **P1 broken**: a feature does not work, no workaround
   - **P2 annoying**: works wrong or has a workaround
   - **P3 polish**: visual glitch, wording, small UX
6. **Rewrite, don't copy.** Write a short clear title and plain steps in English. Keep the reporter's exact wording only for error messages, logs, or values.
7. **Never invent.** If steps, expected behaviour, or the environment are missing, write `?` and list what to ask the reporter under `Ask`. Do not guess causes as facts; a hunch goes under `Notes`, marked as a guess. You may look in `src/` to point at the likely file, but say it is a guess.
8. **Mark non-bugs.** Feature requests and questions go in the `Requests & questions` section at the end, not in the bug list.

## Entry format

```markdown
### [P1] Short title saying what is wrong
- **Area:** Log time & Attendo
- **Reports:** 2 (first seen 2026-12-14)
- **What happens:** …
- **Expected:** …
- **Steps:** 1. … 2. …
- **Environment:** GNOME version / display / version of Sauron, or `?`
- **Ask:** what is still missing (omit if nothing)
- **Notes:** guesses, likely file (`src/...`), related entries
```

## BUGS.md layout

```markdown
# Bugs

Last updated: <date> · <N> open bugs (P0: a, P1: b, P2: c, P3: d)

## Island & notifications
(entries, P0 first)

## …other areas, only those that have entries…

## Requests & questions
- …
```

Inside each area, order entries P0 → P3. Update the header counts every time.

## When you are done

Do not commit anything. Reply in chat with:
- how many new bugs, how many merged into existing ones, how many went to requests
- the P0/P1 titles, so nothing urgent is missed
- the open `Ask` questions, grouped, so the user can send them back to the reporters in one message
