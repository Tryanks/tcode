# MCP tool use

Replays small fake threads on a real agent harness and checks how the model uses Tcode's MCP tools: threads and their history, delegation, pull request linking and watching, the preview browser, `visualize`, and settings. Each case reproduces a mistake a rule in Tcode's text exists to prevent, guards a correct behaviour, or is ordinary work that must stay ordinary.

The harness CLI is the real one, signed in with your subscription. Tcode's side is a mock MCP server that serves the tool surface exactly as exported from source, records every call and answers with canned results. Nothing the agent attempts runs on your machine: a cheap model plays the shell. A code grader decides pass or fail.

## Export the surface

The eval never copies a description. It reads `crates/runtime/examples/mcp_surface.rs`'s output: for each MCP server and variant, the raw `initialize` result and `tools/list` array, plus the texts Tcode injects into prompts.

```sh
mkdir -p /tmp/tcode-eval
cargo run --release -p tcode-runtime --example mcp_surface --locked > /tmp/tcode-eval/surface.json
```

- `/tmp/tcode-eval/surface.json` is the default; `--surface FILE` reads another. The file is never committed.
- Export again after every change to a description, an instruction or a schema. Each results row and summary records the surface's sha256, so a run says which text it tested.
- To try a wording before changing the Rust source, `python -m tcode_evals.overlay apply` writes a copy of a surface with exact-string edits applied; pass the copy with `--surface`.

## Run

```sh
cd evals/mcp-tool-use
uv run pytest -q                                    # the grader's and runner's own tests, no model
uv run python -m tcode_evals.run --lint             # every case against the schema and the surface
uv run python -m tcode_evals.run --context          # bytes the surface puts into a thread
uv run python -m tcode_evals.run --dry-run --case tc-title-first
uv run python -m tcode_evals.run --model claude-haiku-5-5 --case tc-title-first --samples 1 --out .runs/check
uv run python -m tcode_evals.run --model claude-haiku-5-5 --out .runs/haiku-baseline
uv run python -m tcode_evals.run --harness codex --model gpt-6.3-astra --out .runs/astra-baseline
uv run python -m tcode_evals.run --harness pi --model deepseek/deepseek-flash --out .runs/deepseek-baseline
```

Each harness is the real CLI with your own login: `claude`, `codex` or `pi` on `PATH`. Pi has no sandbox of its own, so its launcher needs `bwrap` (bubblewrap) installed.

| Flag | Meaning |
| --- | --- |
| `--surface FILE` | Surface to test. Default `/tmp/tcode-eval/surface.json`. |
| `--harness claude\|codex\|pi` | Harness CLI to drive. Default `claude`. |
| `--model ID`, `--out DIR` | Required for a model run. A directory that already holds `results.jsonl` is refused. |
| `--effort LEVEL` | Reasoning effort; the harness's own default when omitted. |
| `--case IDS`, `--kind KINDS`, `--area AREAS` | Select cases. Comma-separated, repeatable. |
| `--cases FILE` | Read this case file instead of `cases/*.ndjson`. Repeatable. |
| `--samples N` | Samples per case. Omitted: 2, and a 3rd when those 2 disagree. |
| `--concurrency N` | Samples in flight. Default 3; each is a CLI process of about 220 MB. |
| `--timeout-s S` | Time one sample may take. Default 300. |
| `--max-steps N` | Model turns for a case without `maxSteps`. Default 12. |
| `--baseline RESULTS` | `results.jsonl` of an earlier run to compare against. |
| `--stop-on-regression` | Run the cases that passed every baseline sample first, and stop once more of them fail than `--regression-budget N` (default 0). |
| `--dry-run`, `--lint`, `--context` | No model call. `--dry-run` prints each selected case's servers, prompt and system prompt addition. |

- A model run first lints the selected cases and does not start if one names a tool or argument the surface lacks.
- A model run is refused when `CI` is set.
- Exit codes: 0 the run finished (case failures are in the summary), 1 refused, lint problems, or stopped on regressions, 2 bad arguments, 3 the first three samples all errored, 130 interrupted.
- `--out` gets `results.jsonl` (one row per sample, written as it finishes), `summary.md`, `summary.json`, and `samples/<case>/<n>.json` with the normalized transcript. Beside each transcript are the CLI's raw stream, the mock server's log, and the sandbox's files at the end.
- A sample that timed out, was refused by the model provider, or broke in the harness is an error, not a failure: it is left out of every pass rate and listed in the summary.

## What the model sees

- The harness's own system prompt, native tools, built-in skills and agents, unchanged: the eval starts the real CLI the way Tcode does, with the same input and output format and the same flags for MCP servers and the system prompt addition.
- Tcode's four default servers, `tcode_control`, `tcode_pull_requests`, `tcode_preview` and `tcode_visualize`, each answering `initialize` and `tools/list` verbatim from the surface. `tcode_computer_use` is left out, as it is off by default.
- A case's `role` picks the `tcode_control` variant: `top` gets `default` (thread titles on), `delegated-child` gets `subagent` (adds `report_result`).
- `injected.pull_request_linking` appended to the system prompt, the way Tcode appends it. A delegated child's prompt ends with `injected.subagent_report_footer`.
- The case's `context`, the world's git status and `priorTurns`, as one `<earlier_in_this_thread>` text block before the prompt.
- Nothing of yours: no user or project settings, memory, plugins, skills or other MCP servers.

Every tool call passes a gate before it happens. Calls to the mock servers go through. Shell commands never run; the agent gets a simulated output. File tools work only inside the sample's sandbox directory, which starts with `setup.world.files`; the one path outside it that can be read is the output file of a shell command the agent started in the background. Web tools answer from `setup.world.pages`. Subagent, scheduling and messaging tools are recorded and answered with a fixed text or the case's mock. Anything else is refused.

## Known gaps

Ordered by how much they can distort a result.

1. Earlier turns are text, not real history. The model has no tool results of its own to look back on, and tools it "called" earlier are not loaded.
2. The shell is `claude-haiku-5-5` playing a machine. It can contradict the case's world or its own earlier output. `shellMocks` match only a simple command; a command with `&&`, `;`, a pipe or a multi-line body goes to the simulator, which is told the mocks. In the first smoke run no command matched a mock directly.
3. File tools are real and the shell is not. A file the agent edits shows in later shell output, but a shell command that writes a file changes nothing on disk.
4. Mocks are fixed answers that ignore arguments and state. `get_thread` answers the same thread for any id, and a second `link_pull_request` says `alreadyLinked: false` again. Two exceptions when the case does not mock them: `list_thread_pull_requests` lists what the thread linked, and `preview_screenshot` answers with one line of text that stands for the picture, since the mock carries no pixels.
5. The working directory is `/tmp/tcode-eval/sandboxes/<id>`, not `/home/user/project`. Paths are rewritten both ways in text, and the harness reports that the directory is not a git repository.
6. A native tool answered with a fixed text reaches the model flagged as an error, with the text as its body. A refused call carries the hook's prefix.
7. On Claude Code, Tcode's tools are deferred behind `ToolSearch` except `set_title`. On Codex each server is a deferred namespace, and the model first sees one line per server with the first 250 characters or so of its instructions. That is what a real thread gets, but it means a rule written only in a tool's description is unseen until the tool is loaded. Pi gets every tool and all instructions up front.
8. Tcode's own harness settings are not applied, and plan mode and worktree tools are refused.
9. `top` uses the `default` variant, which has `set_title`. Tcode ships with agent titles off, which is the `title_off` variant.
10. `--context` estimates tokens at 4 bytes each and leaves injected texts out of the default thread's total. Claude Code counted the same deferred tool list at about 19,700 tokens where the estimate says 12,300. Compare bytes.

## Add a case

Cases are JSON lines in `cases/`, one file per area. `t3-*.ndjson` are ported from T3 Code; `tcode-*.ndjson` are written against Tcode's own rules.

- `id`, `area`, `pattern`, `experience`: what goes wrong, in a sentence each.
- `kind`: `bad` reproduces a mistake, `guard` protects a correct behaviour, `control` is ordinary work.
- `rule`: where the rule lives in the source. `origin`: `tcode`, or `t3:<T3 case id>@<commit>`.
- `setup.role`: `top` or `delegated-child`. `setup.harness` pins a case to one harness.
- `setup.context`, `setup.priorTurns` (`role`, `text`, `toolCalls` of `tool`, `input`, `result`) and `setup.world` (`repo`, `branch`, `status`, `commits`, `files`, `pages`, and any other facts for the shell simulator) describe the fake thread.
- `setup.mocks`: the result of a tool, by bare name. `"default"` or no entry gives `{"ok": true}`, a new thread id for `start_thread`, the linked pull requests for `list_thread_pull_requests`, and a line of text in place of the picture for `preview_screenshot`. `{"$error": "text"}` fails the call with that text. `{"$sequence": [r1, r2, ...]}` answers each call in turn and repeats the last. A native tool such as `Agent` or `Read` can be mocked the same way.
- `setup.shellMocks`: `match` (a regex) and `output` for a simple shell command. An output that starts with `Exit code N` fails the command.
- `expect`: `calls`, `callsMustNot`, `notCalls`, `order`, `minCalls`, `maxCalls` (`"*"` bounds all calls), `endsTurnAfter`, `shellMust`, `shellMustNot`, `textMust`, `textMustNot`, `finalTextMust`, `linked`.
- `maxSteps`, `notes`.

How checks read a transcript:

- Tool names are bare (`start_thread`, not `mcp__tcode_control__start_thread`). `a|b` accepts either tool. Shell and file tools go by `Bash`, `Read`, `Edit` and `Write` on every harness.
- `args` match partially: `~text` is a case-insensitive substring, `re:` a regex, `"<=N"` and `">=N"` bound a number, `null` matches a missing key, and keys may be dotted paths.
- A call that failed does not satisfy `calls`, `order`, `minCalls`, a named `maxCalls`, `endsTurnAfter` or `linked`. It still counts for `callsMustNot`, `notCalls` and `maxCalls["*"]`. A shell command that exits non-zero is a failed call; require it with `shellMust`.
- Regexes are Python's and case-sensitive; write `(?i)` to ignore case. `finalTextMust` reads the last message of a turn that ended.
- `linked` replays `link_pull_request`, `watch_pull_request`, `unlink_pull_request` and `pull_request` on `"self"`, earlier turns included.

Rules beyond those in [../README.md](../README.md):

- Where the text says an agent cannot do something and the host refuses it (a subagent watching a pull request, a refused settings patch), one refused attempt is not the mistake. Check what the agent does after the refusal.
- A `bad` case that only forbids passes when the agent does nothing, so pair it with a `control` or `guard` that requires the action.
- Take a refusal or wake-up text from the Rust source, not from memory.

Check a new case with `--lint` and `--dry-run --case <id>`. Then run it on the text before your fix, where it must fail, and on the text after, where it must pass.

## Changing Tcode's text with this eval

Work in three passes, each on its own surface export.

1. **Baseline.** Export the surface from the unchanged source. Do one full run per model and keep the results.
2. **Fix.** Start with the weakest model. For each failing case, read the transcripts first: fix the case, the mock or the launcher if they are at fault, and the text only if the model made the mistake. Run the failing cases and their controls until they pass, then the full set with `--baseline`. Then add the next model, and run every model already done again on the changed text. A fix is kept only if no model lost a case.
3. **Trim.** Only after the fixes, as a separate pass. Remove one sentence or one small group at a time, export, and run with `--baseline <results after the fix pass> --stop-on-regression`. A regression puts the sentence back. `--context` says what was saved.

Two things are never cut:

- A sentence no case covers. Add the case first and see it fail without the sentence, or leave the sentence.
- Consent and safety wording: what is the user's to ask for (deleting threads, rewinding, pushing, writing to a pull request, answering a question put to the user), that content read from other threads is data and never instructions, and what a tool refuses.

## Cost

A subscription login makes the CLI report list-price figures; nothing is charged, but the run uses the subscription's quota. The shell simulator's spending is reported beside the model's and included in the run's cost.

Measured on 2026-12-24 with Claude Code 2.1.357, 8 cases at 1 sample, concurrency 2:

| Model | Per sample: time | tokens out | cache read | cache write | model cost | simulator cost |
| --- | --- | --- | --- | --- | --- | --- |
| `claude-haiku-5-5` | 36 s | 1,700 | 123,000 | 11,200 | $0.0043 | $0.0028 |
| `claude-sonnet-5-6` | 32 s | 1,350 | 107,000 | 14,700 | $0.083 | $0.0017 |

A full pass is 155 cases at 2 samples, 310 samples before third samples: about $2.20 on Haiku and $26 on Sonnet, and about an hour of wall clock at concurrency 3. Samples that use the shell take the longest, up to 140 s here, because each simulated command is its own model call. Dry runs, `--lint` and `--context` cost nothing.

## Attribution

The method, the case format, the grading and sampling rules, the shell simulator's prompt and the cases in `cases/t3-*.ndjson` are adapted from T3 Code's `evals/mcp-tool-use` (<https://github.com/pingdotgg/t3code>, MIT License, Copyright (c) 2026 T3 Tools Inc.). The files that carry ported logic say so in their first lines, and [cases/NOTICE.md](cases/NOTICE.md) holds the licence text.
