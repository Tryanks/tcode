Research how the model {model_name} (id `{model_id}`, run through {harness} on the account {account}) is best used, and write its guide for Tcode.

The guide is read by another model, which hands this one work as a subagent and has to know how to get the best out of it.

1. Find what the model's maker publishes about it: its model card, its release notes, its prompting or usage guide, its pricing. Use primary sources (the maker's own site and documentation), search for them, and read them. If the maker published nothing about this exact model, say so and write only what the sources you did find support.
2. Write the guide in English, as a few short paragraphs or a short list, covering: what kinds of work to give the model and what to keep from it; how to brief it; which reasoning effort or other option to start it with, where the maker gives guidance; and its speed and cost next to its maker's other models, where the sources say. End it with a "Sources:" list of the pages it rests on. State only what the sources support; no marketing language.
3. Store it with the tcode_control tool `set_model_guide`, which this thread was given for this model.
4. Reply with the guide you stored.
