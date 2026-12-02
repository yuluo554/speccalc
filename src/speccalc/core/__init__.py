"""内核公共面：领域模型、退出码与声明类型。

依赖方向严格向下：``cli → engines → core → data``；core 不导入任何器官，
也不做文件读写（读入/写出统一在 ``speccalc.io``）。
"""

from speccalc.core.basis import Basis, Clause, ClauseMissing
from speccalc.core.ledger import (
    BLOCKING_VERDICTS,
    EXIT_BLOCKED,
    EXIT_CONTRACT,
    EXIT_INPUT,
    EXIT_OK,
    OK,
    REJECTED,
    VERDICTS,
    CalculationRecord,
    ClauseRef,
    ContractError,
    Report,
)
from speccalc.core.pack import Pack, PackMissing

__all__ = [
    "Basis",
    "Clause",
    "ClauseMissing",
    "ClauseRef",
    "CalculationRecord",
    "ContractError",
    "Report",
    "Pack",
    "PackMissing",
    "OK",
    "REJECTED",
    "VERDICTS",
    "BLOCKING_VERDICTS",
    "EXIT_OK",
    "EXIT_BLOCKED",
    "EXIT_INPUT",
    "EXIT_CONTRACT",
]
