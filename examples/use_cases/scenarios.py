"""Define synthetic inputs and contracts shared by the use-case examples.

Each Scenario pairs four source names with four independent finding names and
initial values. Only the first source changes; the final output aggregates all
findings. Flags select probabilistic planning or historical safety records.
Values are synthetic and do not represent actual customers or incidents.
"""

from dataclasses import dataclass


# Input, finding and initial-value positions correspond; index zero changes.
@dataclass(frozen=True)
class Scenario:
    slug: str
    title: str
    inputs: tuple[str, str, str, str]
    findings: tuple[str, str, str, str]
    initial: tuple[str, str, str, str]
    updated: str
    output: str
    probabilistic: bool = False
    safety: bool = False


# Every scenario updates only its first source; findings and values are positional.
SCENARIOS = {
    "loan-assessment": Scenario(
        "loan-assessment",
        "Loan assessment",
        ("employment", "credit", "identity", "risk"),
        ("eligibility", "credit_assessment", "identity_check", "risk_assessment"),
        ("active", "good", "verified", "low"),
        "inactive",
        "recommendation",
    ),
    "coding-agents": Scenario(
        "coding-agents",
        "Concurrent coding agents",
        ("api_contract", "implementation", "tests", "security_review"),
        (
            "interface_analysis",
            "implementation_review",
            "test_analysis",
            "security_analysis",
        ),
        ("v1", "branch_a", "passing", "reviewed"),
        "v2",
        "integration_review",
    ),
    "evolving-evidence": Scenario(
        "evolving-evidence",
        "Evolving evidence",
        ("evidence_a", "evidence_b", "evidence_c", "method"),
        ("finding_a", "finding_b", "finding_c", "method_check"),
        ("unconfirmed", "supported", "supported", "reproducible"),
        "retracted",
        "research_report",
        probabilistic=True,
    ),
    "supply-chain": Scenario(
        "supply-chain",
        "Dynamic supply planning",
        ("supplier", "inventory", "demand", "transport"),
        (
            "supplier_assessment",
            "stock_assessment",
            "demand_assessment",
            "transport_assessment",
        ),
        ("available", "sufficient", "stable", "open"),
        "unavailable",
        "supply_plan",
    ),
    "incident-investigation": Scenario(
        "incident-investigation",
        "Incident investigation",
        ("threat_intelligence", "assets", "security_policy", "logs"),
        ("threat_finding", "asset_finding", "policy_finding", "log_finding"),
        ("low", "known", "review_required", "clean"),
        "high",
        "incident_report",
        safety=True,
    ),
}
