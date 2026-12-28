### Problem

Squashing an upstream import makes GitHub count the original OpenAI commits as missing from the fork.

### Changes

{changes}

Only the merge into `main` triggers a fork release.

```text
main
+-- Integration merge                   One release
    +-- Original OpenAI commits         No separate releases
```
