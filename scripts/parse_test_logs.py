#!/usr/bin/env python3
"""Honest multi-runtime test-log parser (Python unittest + standalone scripts, Node.js, Rust cargo).

Guarantees:
  - SKIP / ignored / todo tests are NEVER counted as PASS!
  - Line-by-line individual test statuses ([PASS], [FAIL], [ERROR], [SKIP]) take precedence over
    misleading trailing summary fractions (e.g. a log containing "[A12-08] SKIP" followed by "8/8 PASS"
    counts passed=7, skipped=1 and flags `summary_contradiction_detected=True`).
  - Summary fraction extraction inspects ONLY summary lines (never matching fractions embedded inside
    individual `[PASS]` descriptions such as "all 3/3 elements & 2/2 relations PASS").
"""
from __future__ import annotations

import re
from typing import Any, Dict, Optional, Tuple


def _extract_summary_fraction(raw: str) -> Tuple[Optional[int], Optional[int]]:
    """Extract the final summary fraction (e.g. '8/8 PASS' or 'ALL 10/10 ... PASSED!') from non-test lines."""
    summary_p: Optional[int] = None
    summary_tot: Optional[int] = None
    for ln in raw.splitlines():
        s = ln.strip()
        if not s or s.startswith("["):
            continue
        m = re.search(r"\b(\d+)/(\d+)\s+(?:[A-Z0-9._\-\s&]+)?PASS(?:ED)?\b", s, re.IGNORECASE)
        if m:
            summary_p, summary_tot = int(m.group(1)), int(m.group(2))
    return summary_p, summary_tot


def parse_python_script_log(raw: str, exit_code: int) -> Dict[str, Any]:
    """Parse Python unittest OR custom standalone script output honestly."""
    # 1. Standard unittest output ("Ran N tests in ...s" + "OK" / "OK (skipped=S)" / "FAILED (failures=F, errors=E, skipped=S)")
    m_ran = re.search(r"Ran\s+(\d+)\s+tests?\s+in\s+[0-9.]+s", raw)
    if m_ran:
        total = int(m_ran.group(1))
        m_fail = re.search(r"failures=(\d+)", raw)
        m_err = re.search(r"errors=(\d+)", raw)
        m_skip = re.search(r"skipped=(\d+)", raw)
        m_xfail = re.search(r"expected failures=(\d+)", raw)
        m_ux = re.search(r"unexpected successes=(\d+)", raw)
        failed = (int(m_fail.group(1)) if m_fail else 0) + (int(m_ux.group(1)) if m_ux else 0)
        errors = int(m_err.group(1)) if m_err else 0
        skipped = (int(m_skip.group(1)) if m_skip else 0) + (int(m_xfail.group(1)) if m_xfail else 0)
        passed = max(0, total - failed - errors - skipped)
        return {
            "parser_mode": "unittest",
            "total": total,
            "passed": passed,
            "failed": failed,
            "errors": errors,
            "skipped": skipped,
            "summary_contradiction_detected": False,
        }

    # 2. Custom standalone scripts: ALWAYS scan individual per-test lines FIRST so a trailing "8/8 PASS"
    #    can NEVER hide a SKIP, FAIL, or ERROR line!
    line_pass = 0
    line_fail = 0
    line_err = 0
    line_skip = 0
    for ln in raw.splitlines():
        s = ln.strip()
        if not s:
            continue
        if re.match(r"^(?:\[[^\]]+\]\s+SKIP\b|\[SKIP\](?:\s|$))", s, re.IGNORECASE):
            line_skip += 1
        elif re.match(r"^(?:\[[^\]]+\]\s+ERROR\b|\[ERROR\](?:\s|$)|ERROR:)", s, re.IGNORECASE):
            line_err += 1
        elif re.match(r"^(?:\[[^\]]+\]\s+FAIL\b|\[FAIL\](?:\s|$))", s, re.IGNORECASE):
            line_fail += 1
        elif re.match(r"^(?:\[[^\]]+\]\s+PASS\b|\[PASS\](?:\s|$))", s, re.IGNORECASE):
            line_pass += 1

    summary_p, summary_tot = _extract_summary_fraction(raw)
    line_total = line_pass + line_fail + line_err + line_skip
    contradiction = False

    if line_total > 0:
        passed, failed, errors, skipped = line_pass, line_fail, line_err, line_skip
        if exit_code != 0 and failed == 0 and errors == 0:
            if "AssertionError" in raw:
                failed = 1
            else:
                errors = 1
        total = passed + failed + errors + skipped
        if summary_p is not None and (summary_p != passed or (summary_tot is not None and summary_tot != total)):
            contradiction = True
        return {
            "parser_mode": "standalone_line_scanned",
            "total": total,
            "passed": passed,
            "failed": failed,
            "errors": errors,
            "skipped": skipped,
            "summary_contradiction_detected": contradiction,
        }

    # 3. Fallback when script emitted no per-test lines (e.g. only summary or bare exit)
    if summary_p is not None and summary_tot is not None:
        bare_skips = len(re.findall(r"\bSKIP(?:PED)?\b", raw))
        skipped = min(bare_skips, summary_tot)
        passed = max(0, summary_p - skipped) if (summary_p + skipped > summary_tot) else summary_p
        failed = max(0, summary_tot - passed - skipped)
        errors = 0
        if exit_code != 0 and failed == 0:
            errors = 1
        contradiction = skipped > 0 and summary_p == summary_tot
        return {
            "parser_mode": "standalone_summary_fallback",
            "total": passed + failed + errors + skipped,
            "passed": passed,
            "failed": failed,
            "errors": errors,
            "skipped": skipped,
            "summary_contradiction_detected": contradiction,
        }

    if exit_code == 0:
        return {"parser_mode": "exit_code_only", "total": 1, "passed": 1, "failed": 0, "errors": 0, "skipped": 0, "summary_contradiction_detected": False}
    return {
        "parser_mode": "exit_code_only",
        "total": 1,
        "passed": 0,
        "failed": 1 if "AssertionError" in raw else 0,
        "errors": 0 if "AssertionError" in raw else 1,
        "skipped": 0,
        "summary_contradiction_detected": False,
    }


def parse_node_test_log(raw: str, exit_code: int) -> Dict[str, Any]:
    """Parse Node.js native test runner summary (`node --test`)."""
    def _num(label: str) -> int:
        ms = re.findall(rf"(?:^|\s)[#ℹ]?\s*{re.escape(label)}\s+(\d+)\b", raw, re.MULTILINE)
        return int(ms[-1]) if ms else 0

    total = _num("tests")
    passed = _num("pass")
    failed = _num("fail")
    errors = _num("cancelled")
    skipped = _num("skipped") + _num("todo")
    contradiction = (total > 0) and (passed + failed + errors + skipped != total)
    if exit_code != 0 and failed == 0 and errors == 0:
        errors = 1
    return {
        "parser_mode": "node_test",
        "total": total,
        "passed": passed,
        "failed": failed,
        "errors": errors,
        "skipped": skipped,
        "summary_contradiction_detected": contradiction,
    }


def parse_cargo_test_log(raw: str, exit_code: int) -> Dict[str, Any]:
    """Parse Rust `cargo test --workspace` summary across all crate/integration/doc suites."""
    passed = failed = skipped = suites = 0
    for m in re.finditer(r"test result:\s+\w+\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;\s+(\d+)\s+ignored;", raw):
        suites += 1
        passed += int(m.group(1))
        failed += int(m.group(2))
        skipped += int(m.group(3))
    errors = 1 if (exit_code != 0 and failed == 0) else 0
    return {
        "parser_mode": "cargo_test",
        "suites": suites,
        "total": passed + failed + errors + skipped,
        "passed": passed,
        "failed": failed,
        "errors": errors,
        "skipped": skipped,
        "summary_contradiction_detected": False,
    }
