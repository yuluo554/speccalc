"""R2.1a · schema 元校验与 R2.0 负例迁移。

锁三件事：
1. 三份 R2 schema 本身是合法 draft-07（check_schema 3/3）；
2. case / book / verify 三个正例 VALID（书与验证书用最小合成夹具）；
3. R2.0 的 27 条负例（10 条字段 + 17 条 Windows 保留名）全部 REJECTED，
   R2.1a-fix1 新增 1 条（computed + rejected）→ 28 条；计数在本文件与执行记录
   中锁定为 28。

本文件不实现 ``book verify``；verify 夹具只用于 schema 回归。
"""

from __future__ import annotations

import json
import os
import sys

import jsonschema

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src")
if SRC not in sys.path:
    sys.path.insert(0, SRC)

SCHEMA_DIR = os.path.join(ROOT, "docs", "schemas")
FIXTURE_DIR = os.path.join(ROOT, "tests", "fixtures", "r2")


def _load(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def _schema(name):
    return _load(os.path.join(SCHEMA_DIR, name))


CASE_SCHEMA = _schema("calculation-case.schema.json")
BOOK_SCHEMA = _schema("calculation-book.schema.json")
VERIFY_SCHEMA = _schema("book-verify.schema.json")


def _base_case():
    return _load(os.path.join(ROOT, "samples", "r2-contract",
                              "calculation-case.example.json"))


def _base_book():
    return _load(os.path.join(FIXTURE_DIR, "book.positive.json"))


def _base_verify():
    return _load(os.path.join(FIXTURE_DIR, "verify.positive.json"))


def _rejects(schema, instance):
    validator = jsonschema.Draft7Validator(schema)
    errors = list(validator.iter_errors(instance))
    return errors


def _assert_rejected(schema, instance, label):
    errors = _rejects(schema, instance)
    assert errors, "%s 应被 schema 拒绝，但 VALID" % label


def _case_negatives():
    variants = []

    missing = _base_case()
    del missing["standard_versions"]
    variants.append(("case 缺 standard_versions", CASE_SCHEMA, missing))

    bad_value = _base_case()
    for param in bad_value["params"]:
        if param["type"] == "quantity":
            param["value"] = "12000"
            break
    variants.append(("case quantity value 为字符串", CASE_SCHEMA, bad_value))

    empty_sections = _base_case()
    empty_sections["sections"] = []
    variants.append(("case sections 为空", CASE_SCHEMA, empty_sections))
    return variants


def _book_negatives():
    variants = []

    narrative = _base_book()
    narrative["lines"][0]["kind"] = "narrative"
    variants.append(("book narrative 带 result", BOOK_SCHEMA, narrative))

    no_ref = _base_book()
    no_ref["lines"][0]["basis"]["review_status"] = "verified"
    no_ref["lines"][0]["basis"].pop("review_ref", None)
    variants.append(("book verified 无 review_ref", BOOK_SCHEMA, no_ref))

    accepted = _base_book()
    accepted["status"] = "accepted"
    variants.append(("book status=accepted", BOOK_SCHEMA, accepted))

    computed_rejected = _base_book()
    computed_rejected["status"] = "computed"
    computed_rejected["summary"]["rejected"] = 1
    computed_rejected["summary"]["ok"] = 0
    variants.append(("book computed + rejected=1", BOOK_SCHEMA,
                     computed_rejected))
    return variants


def _verify_negatives():
    variants = []

    scope = _base_verify()
    scope["integrity"]["scope"] = "correctness"
    variants.append(("verify integrity.scope=correctness", VERIFY_SCHEMA, scope))

    trusted = _base_verify()
    trusted["verifier"]["trusted_book_numbers"] = True
    variants.append(("verify trusted_book_numbers=true", VERIFY_SCHEMA, trusted))

    exit_code = _base_verify()
    exit_code["exit_code"] = 5
    variants.append(("verify exit_code=5", VERIFY_SCHEMA, exit_code))

    md5 = _base_verify()
    md5["case_ref"]["case_content_hash"] = "md5:abc"
    variants.append(("verify case hash 非 sha256", VERIFY_SCHEMA, md5))
    return variants


def _reserved_negatives():
    variants = []
    for value in ("CON", "con", "NUL", "nul", "PRN", "AUX",
                  "COM1", "COM9", "LPT9"):
        instance = _base_case()
        instance["case_id"] = value
        variants.append(("case_id=%s" % value, CASE_SCHEMA, instance))

    for value in ("CON", "nul", "COM1"):
        instance = _base_book()
        instance["book_id"] = "book:" + value
        variants.append(("book_id=book:%s" % value, BOOK_SCHEMA, instance))

    book_child = _base_book()
    book_child["case_ref"]["case_id"] = "LPT9"
    variants.append(("book case_ref.case_id=LPT9", BOOK_SCHEMA, book_child))

    for value in ("CON", "nul", "LPT9"):
        instance = _base_verify()
        instance["verify_id"] = "verify:%s@sha256:0123456789ab" % value
        variants.append(("verify_id=verify:%s@..." % value,
                         VERIFY_SCHEMA, instance))

    verify_child = _base_verify()
    verify_child["case_ref"]["case_id"] = "CON"
    variants.append(("verify case_ref.case_id=CON", VERIFY_SCHEMA, verify_child))
    return variants


def test_schema_meta_check_all_three():
    checked = 0
    for schema in (CASE_SCHEMA, BOOK_SCHEMA, VERIFY_SCHEMA):
        jsonschema.Draft7Validator.check_schema(schema)
        checked += 1
    assert checked == 3


def test_positive_case_example_is_valid():
    jsonschema.validate(_base_case(), CASE_SCHEMA)


def test_positive_book_fixture_is_valid():
    jsonschema.validate(_base_book(), BOOK_SCHEMA)


def test_positive_verify_fixture_is_valid():
    jsonschema.validate(_base_verify(), VERIFY_SCHEMA)


def test_negative_case_variants_are_rejected():
    variants = _case_negatives()
    for label, schema, instance in variants:
        _assert_rejected(schema, instance, label)
    assert len(variants) == 3


def test_negative_book_variants_are_rejected():
    variants = _book_negatives()
    for label, schema, instance in variants:
        _assert_rejected(schema, instance, label)
    assert len(variants) == 4


def test_negative_verify_variants_are_rejected():
    variants = _verify_negatives()
    for label, schema, instance in variants:
        _assert_rejected(schema, instance, label)
    assert len(variants) == 4


def _verify_r21b_negatives():
    """R2.1b 新增 4 条 verify 负例（不与 R2.0 的 28 条混计）。"""
    variants = []

    accepted = _base_verify()
    accepted["verdict"] = "accepted"
    variants.append(("verify verdict=accepted", VERIFY_SCHEMA, accepted))

    reason = _base_verify()
    reason["reasons"] = [{"code": "made_up", "where": "x", "message": "y"}]
    variants.append(("verify reasons.code=made_up", VERIFY_SCHEMA, reason))

    not_checks = _base_verify()
    not_checks["not_checks"] = ["structural_safety", "engineering_judgement"]
    variants.append(("verify not_checks 缺 code_text_authenticity",
                     VERIFY_SCHEMA, not_checks))

    final = _base_verify()
    final["book_ref"]["status_at_verify"] = "final"
    variants.append(("verify status_at_verify=final", VERIFY_SCHEMA, final))
    return variants


def _r21b_variant(label):
    for item_label, schema, instance in _verify_r21b_negatives():
        if item_label == label:
            return schema, instance
    raise AssertionError("未找到变体：%s" % label)


def test_positive_book_verified_is_valid():
    instance = _base_book()
    instance["status"] = "verified"
    jsonschema.validate(instance, BOOK_SCHEMA)


def test_negative_verify_verdict_accepted_is_rejected():
    schema, instance = _r21b_variant("verify verdict=accepted")
    _assert_rejected(schema, instance, "verify verdict=accepted")


def test_negative_verify_reason_code_unknown_is_rejected():
    schema, instance = _r21b_variant("verify reasons.code=made_up")
    _assert_rejected(schema, instance, "verify reasons.code=made_up")


def test_negative_verify_not_checks_missing_is_rejected():
    schema, instance = _r21b_variant(
        "verify not_checks 缺 code_text_authenticity")
    _assert_rejected(schema, instance,
                     "verify not_checks 缺 code_text_authenticity")


def test_negative_verify_status_at_verify_final_is_rejected():
    schema, instance = _r21b_variant("verify status_at_verify=final")
    _assert_rejected(schema, instance, "verify status_at_verify=final")


def test_total_negative_variants_after_r21b_is_32():
    total = (len(_case_negatives()) + len(_book_negatives())
             + len(_verify_negatives()) + len(_reserved_negatives())
             + len(_verify_r21b_negatives()))
    assert total == 32


def test_negative_reserved_device_name_variants_are_rejected():
    variants = _reserved_negatives()
    for label, schema, instance in variants:
        _assert_rejected(schema, instance, label)
    assert len(variants) == 17


def test_migrated_negative_variants_total_is_28():
    total = (len(_case_negatives()) + len(_book_negatives())
             + len(_verify_negatives()) + len(_reserved_negatives()))
    assert total == 28


def test_reserved_name_guard_allows_non_reserved_names():
    for value in ("CONTRACT-001", "COM10", "CONS", "NULL_POINT",
                  "AUX2", "A.B", "EX-lizhigan-nw-001"):
        instance = _base_case()
        instance["case_id"] = value
        validator = jsonschema.Draft7Validator(CASE_SCHEMA)
        assert list(validator.iter_errors(instance)) == [], value