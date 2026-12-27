# The trackers in detail

| Tracker | Kind | Read | Change | How it was tried |
|---|---|---|---|---|
| [Jira Cloud](jira.md) | cloud | tasks, comments, projects, search, people, history, custom fields | everything in the list below, and custom fields | reading on a real site; changes only on an invented server |
| [Vikunja](vikunja.md) | your own server, tested with 2.9.1 | tasks, comments, projects, search, people | everything in the list below, and the columns of the board | reading and changes on a real server |
| [Kanboard](kanboard.md) | your own server, 1.2.60 or later | tasks, comments, projects, search, people | everything in the list below, and the columns of the board | reading and changes on a real server |
| [Linear](linear.md) | cloud | tasks, comments, teams, search, people, history | everything in the list below, and the statuses of a team | only on an invented server, made from the public documentation |

In all four you can:

* create a task, and change its fields, labels and assignee
* write a comment, and edit your own
* move a task to another status
* link two tasks, and attach a file
* create, change and delete a project (in Linear a team)

Vikunja and Kanboard were tried on real servers with the first version of docket, which was written in Go. The Rust
version has read a real Jira site, and everything else in it was tested only on invented servers so far.

Other trackers, such as GitHub Issues, GitLab and Trello, are not supported now, and Jira Data Center is not either, because its
API is different. You can [write a module](../new-module.md) for your tracker.

To try your own Vikunja or Kanboard, run [examples/tour](../../examples/tour/README.md), a script that uses nearly every command.
