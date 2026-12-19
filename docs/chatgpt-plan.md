# Using a ChatGPT plan

Flick plans with your ChatGPT plan through the Codex CLI. No API key is needed.

## Which model it uses

With the model on **Default**, Flick asks Codex which models your plan has and uses **gpt-6.1-terra** if it's there. Otherwise it uses the plan's own default. A model you pick yourself stays.

Flick also asks for the faster **priority** tier when the model has one. Some models use up your plan sooner on it. To turn it off, use **Settings > Agent > ChatGPT plan > Faster replies**, or `codex_fast_tier` in the config.

If the service refuses the tier or the model, Flick drops the tier, then goes back to the plan's default, and plans the same step again. Settings shows the model in use.

Terra is the default because it finished more tasks in [our comparison](#terra-and-astra).

## One turn per task

Flick starts Codex when it starts itself, so a request doesn't wait for it. A task keeps one Codex turn open (`PlanTask` in `desktop/src/flick/providers/chatgpt.py`):

1. The model calls Flick's tool with its next commands.
2. Flick runs them.
3. Flick steers the new screen into the same turn, the picture first and then the text.

The next step starts a new thread when you stop or say something new, when Codex reports an error, when the rules change, or after 40 steps or 60,000 tokens. `codex_keep_turn = false` uses a new thread for every step.

The first step of a task is sometimes slow to answer. If nothing has come after 4 s, Flick asks a second time, uses whichever answers first and stops the other.

## Terra and astra

December 2026, priority tier, 10 runs per task in a test browser. Median time, and how many runs were right:

| Task | Terra | Astra |
|---|---|---|
| YouTube: open, search, play the first video | 9.8 s, 10 of 10 | 11.2 s, 8 of 10 |
| A form with eight fields | 7.8 s, 10 of 10 | 10.1 s, 10 of 10 |
| 2048, 30 moves | 7.1 s | 15.6 s |

## Saved files

`chatgpt-models.json` in Flick's data folder keeps the last list of models, so the next start doesn't wait for it.
