from __future__ import annotations

from collections.abc import Mapping
from typing import TypeVar

from .generated.v2_all import ToolRequestUserInputParams
from .models import JsonObject

Answers = Mapping[str, str] | None
Request = TypeVar("Request")


def owns_reply(current: Request | None, owner: Request, interrupt_count: int) -> bool:
    return current is owner and interrupt_count == 0


def _answers(request: ToolRequestUserInputParams, answers: Answers) -> JsonObject:
    if not isinstance(answers, Mapping) or set(answers) != {
        q.id for q in request.questions
    }:
        return {}
    result: JsonObject = {}
    for question in request.questions:
        value = answers[question.id]
        if type(value) is not str or not value.strip():
            return {}
        if (
            question.options
            and not question.is_other
            and all(value != option.label for option in question.options)
        ):
            return {}
        result[question.id] = {"answers": [value]}
    return result
