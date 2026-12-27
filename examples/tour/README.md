# tour

The script [tour.sh](tour.sh) shows docket in a real tracker, Vikunja or Kanboard. It makes a project with
four columns and six issues. The issues get a description, a comment, an assignee, labels, a priority, a date, a
link and a file, and they move over the board to Done. Then it shows what docket refuses. Each command
is printed with its answer.

You need docket, a profile for the tracker (`docket login home`), and the right to create a project.

```sh
examples/tour/tour.sh home
```

Each write waits for your `yes`, about 25 times. To let a program answer for you, copy
[confirm.sh](confirm.sh) to a folder where only you can write, and name it with its full path in
`~/.config/docket/settings.json`:

```json
{"program": "/Users/you/bin/confirm.sh"}
```

It says yes only for the project DOCKETDEMO, the one of the tour. Remove the line after the tour, or
every other write is refused.

A second start goes on in the same project and adds six more issues. The tour deletes nothing.
