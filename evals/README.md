# Evals

An eval runs a real model against Tcode's real text and scores what the model does. Use one where a unit test cannot help: model output changes from run to run, and a small change of wording can move it.

Write or run an eval when a change affects what a model sees or does: MCP tool descriptions and schemas, server instructions, text Tcode injects into a prompt, or tool results.

| Eval                          | Measures                                                        |
| ----------------------------- | --------------------------------------------------------------- |
| [mcp-tool-use](mcp-tool-use/) | Whether agents use Tcode's MCP tools correctly in fake threads. |

## How evals run here

- An eval drives the harness CLIs a Tcode user already has (`claude`, `codex`, `pi`), signed in with that person's own subscription. There are no API keys, and an eval never calls a model's HTTP API itself.
- A person starts every model run. A run spends that person's subscription, so evals never run in CI; the runner refuses when `CI` is set. The graders' own tests call no model.
- Python goes through `uv`. Each eval is its own uv project.
- Results go to the directory named by `--out`. `.runs/` inside an eval is gitignored.
- Start with one case and one sample to check the setup.

## The shape of an eval

Every eval follows the same shape, so a new one is easy to write and an old one is easy to run.

- `evals/<eval>/` is a uv project. Its README says what the eval measures, how to run it, how to add a case, and what a run costs.
- Cases are data, in `cases/`. Each case has an `id`, says where it came from, and carries its checks.
- The eval reads the text under test from Tcode's source, through an export the build produces. Never copy prompts, tool descriptions or schemas into an eval. Then the eval always tests the current text.
- Flags: `--model <id>` and `--out <dir>` (both required for a model run), `--case <ids>` when a full run is slow or costly, and `--baseline <earlier results>` to compare.
- A run writes one results row per sample to `--out`, plus a summary for a person.
- The grader is plain logic. Its tests run with `pytest` and need no model.

## Rules for cases

- A case reproduces a bad experience, or guards a good one. Say where it comes from: an incident someone saw, or the rule in Tcode's text that exists to prevent it.
- Add the case before the fix. It must fail on the old text and pass on the new text.
- If you change a case, the changed case must still fail on the text it was written against. Prefer to fix Tcode over loosening a case.
- Add controls: cases where the correct action is ordinary work. They catch a fix that overcorrects.
- Model output varies. Run each case several times. A case passes when more than half of its graded samples pass. Compare against a baseline on the same harness and model, not against an absolute score.
- No user data in cases or fixtures. Use `/home/user/project`, `acme/app` and `example.com`. Read every fixture before you commit it.

## Cost

- Run only the cases your change touches until they pass. Then do one full run per model before the change merges.
- Use the cheapest model that shows the failure.
- Each summary records what the run spent: tokens, time, and the cost the harness reports. Under a subscription that cost is the harness's list-price figure, not a charge; what a run uses up is the subscription's quota.

## Add an eval

1. Copy the shape above from the closest eval.
2. Add its README and a row to the table above.
3. When a second eval needs code that one eval already has (launchers, the shell simulator, sampling, summaries), move that code to a shared package and use it from both. Do not build shared code before a second eval needs it.

## Attribution

The method and these rules are adapted from T3 Code's `evals/README.md` (<https://github.com/pingdotgg/t3code>, MIT License, Copyright (c) 2026 T3 Tools Inc.).
