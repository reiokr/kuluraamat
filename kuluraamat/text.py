"""Teksti normaliseerimine.

Pangaväljavõtete kaupmehenimed on saastunud: suurtähed, topeltühikud,
poekoodid, diakriitika kõikumine ("JAATMEJAAM" vs "jäätmejaam").
Normaliseerime enne igasugust sobitamist ja **sõnade** kaupa, mitte
alamstringina — muidu leiab "rimi" sõnast "KONVERTEERIMISTASU".
"""

from __future__ import annotations

import re
import unicodedata

_NON_ALNUM = re.compile(r"[^a-z0-9]+")


def fold(value: str) -> str:
    """Väiketähed, ilma diakriitikata, kirjavahemärgid tühikuteks."""
    if not value:
        return ""
    decomposed = unicodedata.normalize("NFKD", value)
    stripped = "".join(ch for ch in decomposed if not unicodedata.combining(ch))
    return _NON_ALNUM.sub(" ", stripped.lower()).strip()


def tokens(value: str) -> list[str]:
    folded = fold(value)
    return folded.split() if folded else []


def clean_counterparty(value: str) -> str:
    """Loetav vastaspool: `\\` eraldajad ja topeltühikud korrastatud."""
    if not value:
        return ""
    text = value.replace("\\", " ")
    return " ".join(text.split())
