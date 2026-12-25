from __future__ import annotations

import pytest
from support import SURFACE

from tcode_evals.overlay import OverlayError, apply_edits, differences


def test_an_edit_reaches_every_variant_that_carries_the_sentence() -> None:
    candidate, report = apply_edits(SURFACE, [{"old": "Opérer Tcode.", "new": "Tcode."}])
    variants = candidate["servers"][0]["variants"]
    assert [variant["initialize"]["instructions"] for variant in variants] == ["Tcode.", "Tcode."]
    assert report[0]["places"] == [
        "tcode_control/default instructions",
        "tcode_control/subagent instructions",
    ]
    assert SURFACE["servers"][0]["variants"][0]["initialize"]["instructions"] == "Opérer Tcode."


def test_an_edit_outside_descriptions_and_instructions_is_refused() -> None:
    with pytest.raises(OverlayError, match="edit 1 matches no description"):
        apply_edits(SURFACE, [{"old": "ThreadChange", "new": "Change"}])


def test_differences_name_the_strings_a_candidate_changed() -> None:
    candidate, _ = apply_edits(SURFACE, [{"old": "First message.", "new": "Brief."}])
    assert differences(SURFACE, SURFACE) == []
    assert differences(SURFACE, candidate) == ["tcode_control/default start_thread.message"]
