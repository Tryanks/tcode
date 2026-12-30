---
name: release
description: "Invoke when the maintainer asks to release, cut or publish a version of Tcode, and before writing, editing or reviewing a release's notes (docs/releases/)."
---

# Release

Releasing Tcode is one act: merging `docs/releases/<tag>.md` into `main`. The
[Cut release workflow](../../../.github/workflows/cut-release.yml) tags that
merge and starts the [Release workflow](../../../.github/workflows/release.yml),
which builds every package and publishes them with the file as the release's
notes: its first line the title, the rest the body, then the install and
Docker links and the folded pull request list. The work of a release is
therefore its notes.

A release reaches every user's updater and is not taken back. Start one only
when the maintainer asks for a release; that ask covers the push, the merge
and the publication. Asked only to draft or review notes, stop before step 8.

The notes are for someone who uses Tcode, and answer three questions in this
order:

1. **What is this version?** Its **theme**, in the title and the lead.
2. **What can I do now that I could not before?** Its **highlights**.
3. **Must I do anything when I update?**

The pull request list is the **inventory** the notes are chosen from, not their
outline. GitHub publishes it under the notes, so a note that says a PR's title
again in other words tells the reader nothing.

This skill is derived from the maintainer's review of the notes up to v0.6.7
and binds no one: where it disagrees with the Principles of
[CONTRIBUTING.md](../../../CONTRIBUTING.md) or with what the maintainer asks,
those win.

## Steps

1. **Settle what is released.** The version is the one the maintainer names,
   else the next patch after the latest release. The commit is the tip of
   `origin/main`, and its CI run has passed: wait for one still running, and
   stop and report one that failed.
2. **Take the inventory.** List every pull request merged since the last
   release (`git log --merges <last tag>..origin/main`) and read each one's
   description. Its diff of `locales/en.yml` shows what the interface gained.
   Done when every pull request is placed in exactly one of: a highlight, a
   smaller change, a fix, or left out.
3. **Group by what the user meets.** Several pull requests on one surface are
   one entry, and one large pull request may be several. Left out: dependency
   and icon updates, tests, CI, and refactors a user cannot see.
4. **Choose the theme.** It is the answer to "if a user reads one sentence
   about this version, which one?": usually the change that most widens what a
   user can do. Then choose at most three highlights, the theme first. A
   version with nothing of that weight has no highlights and says so in its
   lead ("This is a maintenance release."). Done when the theme is one
   sentence that names one thing.
5. **Use each highlight in the running app** before writing about it
   (CONTRIBUTING.md, *Verifying real behaviour*, has the throwaway profile and
   the phone shell). Done when each highlight was seen working, or its note
   says which platform, harness or case was not tried.
6. **Write the file** as [The file](#the-file) lays it out, and check it
   against [Checks](#checks), line by line.
7. **Unslop it.** Read [UNSLOP.md](UNSLOP.md) now, with the draft finished,
   and take the file through it sentence by sentence, title and lists
   included, with the [exceptions below](#where-the-notes-differ-from-unslop).
   It changes the wording and keeps every fact, limit and "not tried". Done
   when every sentence has been held against every rule and the file still
   passes [Checks](#checks).
8. **Merge it.** Put the file, and nothing else, on a branch
   from the commit of step 1, open a pull request and merge it with
   `gh pr merge --admin --merge` without waiting for its checks: it adds
   nothing they exercise, and the commit under it passed in step 1. If `main`
   has moved since, return to step 1.
9. **Follow it to the end.** The merge starts Cut release, which starts
   Release. Done when the release is published, reported with its link, or
   when a job failed, reported with the job and the error from its log; the
   tag and the draft stay as they are. Should Cut release have tagged without
   a Release run starting, start it:
   `gh workflow run release.yml --ref <tag> -f tag=<tag>`.

## The file

```markdown
# <tag> — <theme in a few words>

<Lead: two or three sentences. What this version is and what it changes for
the reader. Then, in one sentence, the other highlights.>

## <Highlight, named for what the user can do>

<One paragraph, written from use.>

## Before you update

- <Only what the reader must do, or cannot undo.>

## Smaller changes

- **<Area>** — <one sentence>

## Fixes

- **<Area>** — <what went wrong, as the user saw it, and that it is gone>

Protocol <N> · connects with <version> and later.
```

- **Title.** `# <tag>` or `# <tag> — <theme>`; the workflows refuse anything
  else (`.github/scripts/release-title.sh <tag>` is their check). The theme is what a user would call the version: "Your machines work
  as one", not the feature's internal name.
- **Lead.** It opens on the theme. The version number and the range of
  versions covered are already in the title and the folded list.
- **Highlight.** A paragraph that goes from a situation the reader knows to
  what they can do now: what was in the way, what happens now, and where it
  is, with the interface path in bold as the interface spells it
  (**Settings → Machine group → Inbound**). Then its limits and what was not
  tried. Every switch and rule of the feature belongs in `docs/`, and the
  highlight links there.
- **Before you update.** Present only when there is something to do or
  something that cannot be undone: a file format an older version cannot
  read, a default that changed, devices that must be updated together.
- **Smaller changes and Fixes.** One line each, the only lists in the file. A
  section with nothing in it is left out.
- **Credit.** An entry that someone other than the maintainer contributed ends
  with their `@login`.
- **Last line.** `PROTOCOL_VERSION` from `crates/protocol/src/version.rs` and
  the release that `MIN_PROTOCOL_VERSION` belongs to (Principle 9). When the
  minimum rises, that is the first entry of **Before you update** instead.
- **Words only.** The notes carry no screenshot or other image, and a
  release adds nothing to the repository but this one file: the maintainer
  ruled both out. What a picture would show, the highlight says.
- **Links** to the repository's documents are relative to the file:
  `../remote.md`. The workflow pins them to the tag.
- **Voice.** English, plain statements in the interface's own words, the
  reader as "you".

## Where the notes differ from Unslop

- **Dashes** (rule 13) stay where the file's layout has them: after the tag in
  the title, which the workflows check, and after the area of a list entry.
  Sentences have none.
- **The interface's own words** stay as the interface spells them, "harness"
  (rule 26) and the arrows of a path such as **Settings → Machine group**
  (rule 33) included.

## Checks

- The title's theme and the lead's first sentence name the same one thing.
- No heading is a pull request's title, and no entry only restates one.
- At most three highlights; each is a paragraph, has a before and a now, and
  says where it is.
- A highlight was used in the running app, or says what was not tried.
- **Before you update** holds every action and every one-way step, and
  nothing else.
- Compatibility is the last line alone unless the reader must act on it.
- Nothing the workflow adds is in the file: platform requirements, signing,
  Docker, the pull request list.
- The file holds no image, and the pull request holds no other file.

## One change, written both ways

From v0.6.7, whose largest pull request was "Rebuild machine groups as one
person's machines: settings limit, nothing is hard-coded".

Outlined from the inventory:

> ### Machine groups are one person's machines
>
> A machine group is now built as what it is: the machines of one person.
> Every `tcode_control` tool that reads or operates threads and projects takes
> a `machine`. Two settings limit it, and a refusal names the one that refused:
> …

Written from use:

> ## A thread can work on your other machines
>
> A thread on your laptop can now read, start and steer threads on your
> desktop or NAS, as it already could on its own machine. Until this release
> the other machines of a group were treated as strangers: a thread could do
> little more there than start another thread, and most refusals just said
> "unknown thread". You set how far this goes on each machine, in
> **Settings → Machine group → Inbound**: Off, Read only, Dispatch only or
> All. [Machine groups](../remote.md#machine-groups) has every setting.
