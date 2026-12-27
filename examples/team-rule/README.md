# team-rule

A team wants a reviewer on every issue before it goes to Review. Their Jira does not check that, so
they wrote [rules.yaml](rules.yaml):

```yaml
# The team wants a reviewer in each issue before the review. Jira does not ask for it.
projects:
  DEMO:
    require:
      Review: [reviewer]
```

You give the file to your profile:

```sh
docket login work --rules rules.yaml
```

From then on docket refuses the move while nobody is the reviewer. The demo has [its own
rules](../rules.yaml) built in, and this rule is one of them, so you can try it without an account:

<!-- run: docket --demo plan move DEMO-1 Review -->
```console
$ docket --demo plan move DEMO-1 Review
refused: rule_violation
  tried:   move for DEMO-1
  cause:   the rules file requires a value before the move to "Review", and these fields are empty: reviewer
  next:    set the fields first
  retry:   only after the step above; the same call fails again now
$ echo $?
21
```

Do what the refusal says, and then make the plan for the move again:

<!-- run: docket --demo plan set DEMO-1 "reviewer=@Ben Demo" -->
```console
$ docket --demo plan set DEMO-1 "reviewer=@Ben Demo"
plan: jira set_fields (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      reviewer: (empty) -> "Ben Demo (acc-ben)"
  valid until: 2030-01-02T13:00:00Z
  hash:        24f2e581d219d34c5de51cd973ee2b766421b3aab2517591a9d678111f905501
```

The demo starts fresh with each command, so there the move is refused again. In your own tracker it works after
`docket apply`.

`reviewer` is a custom field, so your profile also needs [a name for it](../../docs/guide.md#custom-fields).
The rule only applies to docket. In the browser people can still move the issue without a reviewer.
