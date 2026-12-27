#!/bin/sh
# confirm.sh says yes to the plans of the tour and to nothing else. It gets the plan as JSON on the standard input.
project=DOCKETDEMO
target=$(tr -d '\n' | sed -n 's/^[^[]*"target": *"\([^"]*\)".*/\1/p' | sed 's/ (profile [a-z0-9_-]*)$//')
case $target in
"$project"-[0-9]* | "a new issue in $project" | "the project $project" | "the project $project: "* | "a new project $project") exit 0 ;;
esac
echo "only the project $project of the tour is allowed here"
exit 1
