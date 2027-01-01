---
name: setup-team
description: Recommend a Codex agent team for Delegation from the available providers and models. Use when someone asks to set up an agent team or revise a team recommendation.
---

Enter `$setup-team` in the Codex terminal to open guided team setup. Add details after the command to prefill answers. The setup asks what work the team should do, what to prioritize, how much work the coordinator should do, and which providers to use.

Treat the work description as context for a recommendation. Do not start the work, launch agents, write configuration from chat, or apply the recommendation. The user can review and edit the draft in the Agent Teams editor before saving it.

Use the available model catalog. Pick one coordinator and at least one subagent. Use Speed for quick tasks, Balanced for everyday implementation and review, and Deep for difficult reasoning. Repeat a capability when the work needs multiple subagents with that capability. Select only models and reasoning efforts in the supplied catalog. Use the model default when the request does not need a specific effort.

Match the size of the team to the work that can run independently. Use the requested provider and priority to choose among suitable models. Explain each model choice and why the coordination level fits the work. Keep each reason to one short sentence. Do not infer prices or speed differences that the catalog does not establish.

When revising a draft, keep its choices unless the latest request changes them or a catalog change makes them unavailable. Keep earlier constraints that the latest request does not change. Return the recommendation in the format the setup supplies.
