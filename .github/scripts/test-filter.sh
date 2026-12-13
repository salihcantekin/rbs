#!/usr/bin/env bash
# Sets RBS_TESTS in $GITHUB_ENV: the nextest filter of the tests a pull request runs.
#
# A pull request builds every test binary (so a compile error anywhere still fails it)
# but runs only the tests of the crates it can break: `cargo xtask affected` (the
# per-change gate of CLAUDE.md), which follows reverse dependencies and files a crate's
# sources name. Every other run (nightly on main, by hand) and a pull request that
# changes CI itself (.github/) or a build-wide file run every test. The nightly run
# checks the rest each morning (owner, 2026-12-13: pull request checks as fast as
# possible). The checkout must have fetch-depth 2: a pull request's checkout is its
# merge commit, whose first parent is the base branch.
set -euo pipefail

filter='all()'
if [ "${GITHUB_EVENT_NAME:-}" = pull_request ]; then
  if files=$(git diff --name-only HEAD^1 HEAD) && list=$(cargo xtask affected --base HEAD^1 --head HEAD list); then
    if grep -q '^\.github/' <<< "$files"; then
      echo "this pull request changes CI; running every test"
    elif [ "$list" = "(whole workspace)" ]; then
      echo "a build-wide file changed; running every test"
    elif [ -z "$list" ]; then
      filter='none()'
    else
      filter=$(sed 's/.*/package(=&)/' <<< "$list" | paste -sd'|' -)
    fi
  else
    echo "could not work out the affected crates; running every test"
  fi
fi
echo "RBS_TESTS=$filter" >> "$GITHUB_ENV"
echo "Tests run: \`$filter\`" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
echo "RBS_TESTS=$filter"
