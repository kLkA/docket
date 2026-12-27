# agent-change

In this example an agent plans to reassign an issue and you confirm it. It only uses the command, and
`--demo` needs no account.

The agent makes a plan:

<!-- run: docket --demo plan assign DEMO-1 "@Ben Demo" -->
```console
$ docket --demo plan assign DEMO-1 "@Ben Demo"
plan: jira assign (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      assignee: "Ana Demo (acc-ana)" -> "Ben Demo (acc-ben)"
  valid until: 2030-01-02T13:00:00Z
  hash:        11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
```

It passes the hash on to you, and you run `apply` in your terminal. Your hash will be a different
one.

<!-- run: docket --demo apply $PLAN -->
```console
$ docket --demo apply 11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
plan: jira assign (nothing is written yet)
  as:          Ana Demo (user acc-ana) at https://demo.example
  target:      DEMO-1: The export has no header row
  change:      assignee: "Ana Demo (acc-ana)" -> "Ben Demo (acc-ben)"
  valid until: 2030-01-02T13:00:00Z
  hash:        11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57

  service: jira, assign
  as:      Ana Demo (user acc-ana) at https://demo.example
  target:  DEMO-1: The export has no header row
Apply this plan? Type yes: yes
done: assign DEMO-1, status In Progress
  https://demo.example/browse/DEMO-1
```

If the agent tries the same plan once more, nothing happens:

<!-- run: docket --demo apply $PLAN -->
```console
$ docket --demo apply 11151e71969532d13de00e4c673500ff0c5dcd7319f749cabd865cc95347cd57
refused: already_applied
  tried:   apply the plan 11151e719695 (write)
  cause:   this plan was applied before, and a plan runs once
  next:    make a new plan if you want the same write again
  retry:   no, the same call gives the same answer
$ echo $?
24
```

`docket --demo show DEMO-1` still shows Ana as the assignee, because the fake Jira starts fresh with
each command and only the plans are kept on disk.

If the agent has a terminal, it could type `yes` itself. [Confirming a
plan](../../docs/guide.md#confirming-a-plan) describes other ways to confirm.
