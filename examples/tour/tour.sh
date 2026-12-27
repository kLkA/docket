#!/bin/sh
# tour.sh shows what docket can do in a tracker with a board. It makes a project and six issues, and it prints each command and its answer.
# Usage: tour.sh <profile> [project key]
set -eu
profile=${1:?give the name of a profile; docket status lists them}
project=${2:-DOCKETDEMO}
docket=${DOCKET:-docket}
export DOCKET_PROFILE="$profile"
files=$(mktemp -d)
trap 'rm -f "$files"/*; rmdir "$files"' EXIT
answer=$files/answer

# show prints a command and runs it.
show() {
	printf '\n$ docket'
	for a in "$@"; do
		case $a in *[!A-Za-z0-9_./@=:-]* | '') printf " '%s'" "$a" ;; *) printf ' %s' "$a" ;; esac
	done
	printf '\n'
	code=0
	"$docket" "$@" >"$answer" 2>&1 || code=$?
	cat "$answer"
	return $code
}

# change makes a plan and applies it. The key of a new issue is in $key after that.
change() {
	show plan "$@"
	hash=$(sed -n 's/^  hash: *//p' "$answer")
	show apply "$hash"
	key=$(sed -n 's/^done: create_issue \([^,]*\),.*/\1/p' "$answer")
}

# refused runs a command that has to stop.
refused() {
	if show "$@"; then
		echo "tour: this command should have been refused" >&2
		exit 1
	fi
}

title() { printf '\n== %s ==\n' "$*"; }
has() { sed -n 's/^  statuses: //p' "$answer" | tr ',' '\n' | sed 's/^ //' | grep -qx "$1"; }
rename() { if has "$1"; then change status-rename "$project" "$1" "$2" && show project show "$project"; fi; }
new() { change create "$project" "$@"; }

title 'The account'
show check
tracker=$(sed -n '1s/:.*//p' "$answer")
case $tracker in
vikunja) query='done = false' blocks=blocking ;;
kanboard) query='status:open' blocks=blocks ;;
*) echo "tour: this tour is for vikunja and kanboard" >&2 && exit 2 ;;
esac

title 'A project with four columns'
if show project show "$project"; then
	echo 'The project is there, so the tour goes on in it.'
else
	change project-create "$project" title='Docket demo' description='Made by the tour of docket. You can delete it.'
	show project show "$project"
fi
rename To-Do 'To Do'
rename Backlog 'To Do'
rename Ready 'In Progress'
rename Doing 'In Progress'
rename 'Work in progress' 'In Review'
has 'In Review' || change status-add "$project" 'In Review'
show project show "$project"
show project list

title 'Six issues'
due=$(date -v+7d +%F 2>/dev/null || date -d "@$(($(date +%s) + 604800))" +%F)
printf 'Every room has a sensor. The page shows one number for each.\n\n- read the sensors\n- draw the page\n' >"$files/about.md"
new title='Show the temperature of each room' --description-file "$files/about.md" priority=3 due_date="$due" --label feature
page=$key
new title='The sensor in the kitchen sends no data' priority=2 --label bug
sensor=$key
new title='Choose a colour for warm and cold'
colour=$key
new title='Ask before the heating goes off' --label feature
ask=$key
new title='Write down how to add a room' --label docs
docs=$key
new title='Test the page on a phone' due_date="$due"
phone=$key

title 'People, comments, links and files'
change assign "$page" me
change assign "$sensor" me
change comment "$sensor" --text 'The battery was empty. The new one is in, and it sends again.'
change comment "$page" --text 'The first version shows three rooms.'
change set "$colour" title='Choose the colours for warm and cold' priority=1 --add-label design
change link "$sensor" "$blocks" "$page"
printf 'room,temperature\nkitchen,21.5\nhall,18.0\n' >"$files/rooms.csv"
change attach "$page" "$files/rooms.csv"

title 'Over the board'
change move "$sensor" 'In Progress'
change move "$sensor" 'In Review'
change move "$sensor" Done
change move "$page" 'In Progress'
change move "$page" 'In Review'
change move "$colour" 'In Progress'
change move "$docs" Done
if [ "$tracker" = kanboard ]; then change move "$docs" closed; fi # there a column does not close a task

title 'What docket refuses'
refused plan project-delete "$project"
refused changelog "$page"
refused plan set "$ask" colour=red
refused plan move "$phone" Nowhere
refused apply "$hash"

title 'The result'
show show "$page" --comments
show show "$sensor" --comments
show search "$query" --limit 20
show log --limit 5
printf '\nThe tour is over: project %s, issues %s %s %s %s %s %s\n' "$project" "$page" "$sensor" "$colour" "$ask" "$docs" "$phone"
