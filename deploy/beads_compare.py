"""Whether a beads store still holds everything it held before a clean-up.

  python3 beads_compare.py BEFORE AFTER

BEFORE and AFTER are folders with issues.jsonl (bd export --all), config.json (bd config list
--json) and kv.json (bd kv list --json). Everything in BEFORE must be in AFTER. The one
difference allowed is what another bd command did meanwhile: new issues and entries, and an
issue's own fields when its updated_at is newer. Names what is missing or changed, and exits 1.
"""

import json
import os
import sys

RELATIONS = ("comments", "dependencies", "labels")
# Derived from the relations, which other issues change too.
DERIVED = ("comment_count", "dependency_count", "dependent_count", "revision")


def load_issues(folder):
    with open(os.path.join(folder, "issues.jsonl"), encoding="utf-8") as f:
        return {issue["id"]: issue for issue in map(json.loads, f)}


def load_json(folder, name):
    with open(os.path.join(folder, name), encoding="utf-8") as f:
        return json.load(f)


def as_set(entries):
    return {json.dumps(entry, sort_keys=True) for entry in entries or []}


def compare(before, after):
    problems = []
    updated = 0
    old_issues, new_issues = load_issues(before), load_issues(after)
    if not old_issues:
        problems.append("there were no issues before")
    for key, old in old_issues.items():
        new = new_issues.get(key)
        if new is None:
            problems.append(f"issue {key} is gone")
            continue
        for relation in RELATIONS:
            lost = as_set(old.get(relation)) - as_set(new.get(relation))
            if lost:
                problems.append(f"issue {key}: {len(lost)} of its {relation} are gone or changed")
        fields = (old.keys() | new.keys()) - set(RELATIONS) - set(DERIVED)
        changed = sorted(field for field in fields if old.get(field) != new.get(field))
        if changed and new.get("updated_at", "") > old.get("updated_at", ""):
            updated += 1
        elif changed:
            problems.append(f"issue {key}: changed {', '.join(changed)}")
    for name in ("config.json", "kv.json"):
        old, new = load_json(before, name), load_json(after, name)
        problems += [f"{name}: {key} changed" for key in sorted(old) if new.get(key) != old[key]]
    print(f"issues={len(old_issues)} all there; meanwhile others added "
          f"{len(new_issues.keys() - old_issues.keys())} and updated {updated}"
          if not problems else "\n".join(problems))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(compare(sys.argv[1], sys.argv[2]))
