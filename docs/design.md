# Architecture

A script or an agent can call a tracker directly, and then nobody sees the change before it is made. docket puts a stored
plan and a `yes` between the two.

![You, a script or an agent start docket. Inside docket, the command calls the core. The core uses the base, which asks for the yes and stores plans, and one tracker module, which calls the API of the tracker.](architecture.svg)

`docket` is one program built from small crates. It starts, answers and exits. The core holds everything that is true for
any tracker: what a task is, the rules of your team, the comparison before and after a write. A module knows one API and
nothing about plans. The base knows about plans and nothing about tasks.

## The path of one change

1. `docket plan` reads the task, checks your rights and rules, and saves the change together with the values it depends
   on. The SHA-256 hash of all this is the name of the plan.
2. `docket apply HASH` reads the task again. If one of those values is different now, it stops with `target_changed`.
3. The base asks for the `yes`: in the terminal, through a program you chose, or as a signed approval.
4. You may have taken a while, so docket checks the task once more. Then it marks the plan as started and sends the
   change as one request.
5. It reads the task back and reports every value that differs from the plan.

If the tracker clearly refuses, you can apply the plan again. If the connection breaks in step 4, nobody knows whether the
change arrived. docket reports `outcome_unknown` and never sends that plan again.

## Three decisions

### You approve a hash

With a `--yes` flag, a script could show one change and send another. The hash ties your answer to
the text you read. The price is that every change needs its own plan, so docket is slow for bulk work.

### Only a settings file can name the program that confirms

An agent controls flags and variables, so it could pick a
program that always says yes. The price is less comfort in scripts, and a broken settings file stops every write.

### The core does not know the trackers

All four modules have to pass the same tests, and so does a new one. The price is that docket does not hide the differences: you search Jira in JQL and Kanboard in its own language.

## What this does not cover

Between the last check and the write there is a short moment in which somebody else's change goes unseen, because the
trackers have no "write only if unchanged" call. And a program that runs as your user can read the token and skip docket.
[SECURITY.md](../SECURITY.md) says more.

What Jira answers and what was never tried there is in [its own page](trackers/jira.md#not-verified). The model that the four trackers share
is in [Four trackers](design-second-tracker.md).
