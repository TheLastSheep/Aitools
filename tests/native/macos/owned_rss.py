"""Account for a candidate's process group and descendants in a single ps snapshot."""

from collections import defaultdict
import subprocess


def sum_owned_rss(table, leader):
    return sum_owned_groups_rss(table, (leader,))


def sum_owned_groups_rss(table, leaders):
    return _sum_groups(table, {leader: leader for leader in leaders})


def sum_reparented_group_rss(table, group, current_owner):
    """Measure a retained group after a verified successor outlives its leader."""
    return _sum_groups(table, {group: current_owner})


def _sum_groups(table, witnesses):
    if not witnesses:
        raise ValueError("No candidate process-group witnesses")
    members = {}
    children = defaultdict(list)
    pending = []
    for row in table.splitlines():
        pid, parent, group, rss = map(int, row.split())
        if pid <= 0 or parent < 0 or group < 0 or rss < 0 or pid in members:
            raise ValueError("Invalid process table observation")
        members[pid] = group, rss
        children[parent].append(pid)
        if group in witnesses:
            pending.append(pid)
    for group, owner in witnesses.items():
        if owner not in members or members[owner][0] != group or members[owner][1] == 0:
            raise ValueError("Cannot verify the candidate's process-group member")

    total = 0
    included = set()
    while pending:
        pid = pending.pop()
        if pid in included:
            continue
        included.add(pid)
        total += members[pid][1]
        pending.extend(children[pid])
    return total


def read_owned_rss(leader):
    return read_owned_groups_rss((leader,))


def read_owned_groups_rss(leaders):
    snapshot = subprocess.check_output(["ps", "-axo", "pid=,ppid=,pgid=,rss="], text=True, timeout=5)
    return sum_owned_groups_rss(snapshot, leaders)
