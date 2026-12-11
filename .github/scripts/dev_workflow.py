"""The role-to-label map of the issue-workflow tools: .github/dev-workflow.toml.

Upstream: none; this loader implements the one proposed in
https://github.com/NEWSLabNTU/nano-ros/issues/6210 (one TOML file, read by one
loader, whose defaults are nano-ros's own label names). Replace it with the
shared one when that issue lands.

    roles = dev_workflow.load()        # .github/dev-workflow.toml, or the defaults
    roles.hold, roles.area, ...
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import re

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    import tomli as tomllib

PATH = Path(__file__).resolve().parent.parent / "dev-workflow.toml"


@dataclass(frozen=True)
class Roles:
    """Label names by role. The defaults are nano-ros's (#6210)."""

    hold: tuple = ("S-held", "S-parked", "S-blocked")
    release: str = r"^R-(nros\d+)$"
    area: str = "A-"
    klass: str = "C-"
    triage: str = "needs-triage"
    triaged_by: tuple = ("area", "class")
    ready: str = ""

    def release_of(self, labels):
        """Return the Release value the labels name, the highest of several, or None."""
        if not self.release:
            return None
        pattern = re.compile(self.release)
        found = [m.group(1) for x in labels if (m := pattern.match(x))]
        if not found:
            return None
        return sorted(found, key=lambda r: [int(d) for d in re.findall(r"\d+", r)] or [0])[-1]

    def is_hold(self, label):
        return label.casefold() in {h.casefold() for h in self.hold}

    def triaged_labels(self, labels):
        """Return the labels that mark an issue as triaged."""
        prefixes = tuple({"area": self.area, "class": self.klass}[r] for r in self.triaged_by)
        return [x for x in labels if prefixes and x.startswith(prefixes)]


def parse(text):
    """Roles from the TOML text of a dev-workflow.toml."""
    doc = tomllib.loads(text).get("roles", {})
    known = {"hold", "release", "area", "class", "triage", "triaged_by", "ready"}
    unknown = sorted(set(doc) - known)
    if unknown:
        raise ValueError(f"dev-workflow.toml: unknown roles {unknown}")
    if not set(doc.get("triaged_by", ())) <= {"area", "class"}:
        raise ValueError("dev-workflow.toml: triaged_by takes area and class only")
    base = Roles()
    return Roles(
        hold=tuple(doc.get("hold", base.hold)),
        release=doc.get("release", base.release),
        area=doc.get("area", base.area),
        klass=doc.get("class", base.klass),
        triage=doc.get("triage", base.triage),
        triaged_by=tuple(doc.get("triaged_by", base.triaged_by)),
        ready=doc.get("ready", base.ready),
    )


def load(path=PATH):
    """Return the roles of this repository, or the defaults when the file is absent."""
    path = Path(path)
    if not path.is_file():
        return Roles()
    return parse(path.read_text(encoding="utf-8"))
