"""Kategooriad ja reeglid.

Reegel on muster, mis sobitub **tervete sõnade** kaupa (mitte alamstringina)
vastaspoole nime või selgituse peale. `*` mustri lõpus tähendab algustähte:
`hooldaja*` tabab "hooldajatoetus", aga mitte "hooldus".

Prioriteet: väiksem number = varem. Säästmine (0) ja pereliikme ülekanne (5)
käivad enne kõiki kaupmehe-reegleid.
"""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass

from .model import Category, Kind
from .text import fold, tokens

# Tõsta seda, kui seemnereegleid muudad. Siis arvutatakse juba imporditud
# reeglipõhised read järgmisel käivitamisel uuesti üle (käsitsi määratud
# kategooriaid ei puututa).
SEED_RULES_VERSION = 3

CATEGORIES: tuple[Category, ...] = (
    # --- kulud ---
    Category("Toidukaubad", Kind.EXPENSE, "#5b9d4a", 10),
    Category("Rõivad & jalatsid", Kind.EXPENSE, "#8a5a7a", 15),
    Category("Kodu & remont", Kind.EXPENSE, "#b87333", 20),
    Category("Korteriühistu", Kind.EXPENSE, "#8c6d4f", 30),
    Category("Kütus", Kind.EXPENSE, "#c0392b", 40),
    Category("Elekter", Kind.EXPENSE, "#d4a017", 50),
    Category("Side & internet", Kind.EXPENSE, "#2e7bb5", 60),
    Category("Kindlustus", Kind.EXPENSE, "#6b5b95", 70),
    Category("Prügi & jäätmed", Kind.EXPENSE, "#7f8c3a", 80),
    Category("Ravimid ja ravikulud", Kind.EXPENSE, "#a05a5a", 85),
    Category("Parkimine", Kind.EXPENSE, "#4a6d7c", 90),
    Category("Pangatasu", Kind.EXPENSE, "#7d7d7d", 100),
    Category("Tarkvara", Kind.EXPENSE, "#3f8f8f", 110),
    Category("Tehnika & seadmed", Kind.EXPENSE, "#5a6b8c", 120),
    # --- tulud ---
    Category("Üüritulu", Kind.INCOME, "#2e8b57", 210),
    Category("Kommunaalide hüvitis", Kind.INCOME, "#3aa76d", 220),
    Category("Toetused", Kind.INCOME, "#4caf7d", 230),
    Category("Muu tulu", Kind.INCOME, "#7fbf9f", 240),
    # --- liikumised ---
    Category("Ülekanne pereliikmega", Kind.TRANSFER, "#8e7cc3", 310),
    Category("Säästmine (ümardus)", Kind.SAVINGS, "#9b8bb4", 320),
)

CATEGORY_BY_NAME: dict[str, Category] = {c.name: c for c in CATEGORIES}


@dataclass(frozen=True, slots=True)
class Rule:
    pattern: str
    category: str
    field: str = "both"  # "counterparty" | "description" | "both"
    priority: int = 50

    @property
    def label(self) -> str:
        return f"{self.pattern} → {self.category}"


# (prioriteet, väli, muster, kategooria)
_RULE_TABLE: tuple[tuple[int, str, str, str], ...] = (
    (1, "description", "rahakogujasse", "Säästmine (ümardus)"),
    (2, "description", "pohipaketi tasu", "Pangatasu"),
    # tulud
    (10, "description", "kommunaal*", "Kommunaalide hüvitis"),
    (11, "description", "uur", "Üüritulu"),
    (12, "description", "hooldaja*", "Toetused"),
    (13, "description", "toetus", "Toetused"),
    # toidukaubad
    (20, "counterparty", "selver", "Toidukaubad"),
    (20, "counterparty", "prisma", "Toidukaubad"),
    (20, "counterparty", "maxima", "Toidukaubad"),
    (20, "counterparty", "coop", "Toidukaubad"),
    (20, "counterparty", "rimi", "Toidukaubad"),
    (20, "counterparty", "lidl", "Toidukaubad"),
    (20, "counterparty", "comarket", "Toidukaubad"),
    # rõivad ja jalatsid
    (25, "counterparty", "weekend eeden", "Rõivad & jalatsid"),
    (25, "counterparty", "reserved", "Rõivad & jalatsid"),
    (25, "counterparty", "sportland", "Rõivad & jalatsid"),
    (25, "counterparty", "decathlon", "Rõivad & jalatsid"),
    (25, "counterparty", "klick", "Rõivad & jalatsid"),
    (25, "counterparty", "denim dream", "Rõivad & jalatsid"),
    (25, "counterparty", "mohito", "Rõivad & jalatsid"),
    (25, "counterparty", "cropp", "Rõivad & jalatsid"),
    (25, "counterparty", "sinsay", "Rõivad & jalatsid"),
    (25, "counterparty", "new yorker", "Rõivad & jalatsid"),
    (25, "counterparty", "zara", "Rõivad & jalatsid"),
    # kodu ja remont
    (30, "counterparty", "k rauta", "Kodu & remont"),
    (30, "counterparty", "ehituse abc", "Kodu & remont"),
    (30, "counterparty", "puumarket", "Kodu & remont"),
    (30, "counterparty", "senukai", "Kodu & remont"),
    (30, "counterparty", "jysk", "Kodu & remont"),
    (30, "counterparty", "depo", "Kodu & remont"),
    (30, "counterparty", "espak", "Kodu & remont"),
    (30, "counterparty", "bauhof", "Kodu & remont"),
    # Magaziin on sega- ja kodukaupade pood, mitte toidupood
    (30, "counterparty", "magaziin", "Kodu & remont"),
    # korteriühistu (üldine muster, mitte konkreetne aadress)
    (35, "counterparty", "korteriuhistu", "Korteriühistu"),
    # lühend KÜ (nt "TARTU LINN, SÕPRUSE PST 3 KÜ")
    (35, "counterparty", "ku", "Korteriühistu"),
    # kütus
    (40, "counterparty", "tankla", "Kütus"),
    (40, "counterparty", "olerex", "Kütus"),
    (40, "counterparty", "circle k", "Kütus"),
    (40, "counterparty", "alexela", "Kütus"),
    (40, "counterparty", "neste", "Kütus"),
    # elekter
    (50, "counterparty", "elektrum", "Elekter"),
    (50, "counterparty", "elektrilevi", "Elekter"),
    # side
    (60, "counterparty", "telia", "Side & internet"),
    (60, "counterparty", "tele2", "Side & internet"),
    (60, "counterparty", "elisa", "Side & internet"),
    # kindlustus
    (70, "counterparty", "rendin", "Kindlustus"),
    (70, "counterparty", "kindlustus", "Kindlustus"),
    # prügi
    (80, "counterparty", "ragn sells", "Prügi & jäätmed"),
    (80, "counterparty", "jaatmejaam", "Prügi & jäätmed"),
    # tervis
    (85, "counterparty", "apteek", "Ravimid ja ravikulud"),
    (85, "counterparty", "sudameapteek", "Ravimid ja ravikulud"),
    (85, "counterparty", "tervis*", "Ravimid ja ravikulud"),
    (85, "counterparty", "arst*", "Ravimid ja ravikulud"),
    (85, "counterparty", "kliinik", "Ravimid ja ravikulud"),
    (85, "counterparty", "haigla", "Ravimid ja ravikulud"),
    (85, "counterparty", "hambaarst", "Ravimid ja ravikulud"),
    (85, "counterparty", "meditsiin", "Ravimid ja ravikulud"),
    (85, "counterparty", "registratuur", "Ravimid ja ravikulud"),
    (85, "counterparty", "meliva", "Ravimid ja ravikulud"),
    (85, "counterparty", "vthk", "Ravimid ja ravikulud"),
    # parkimine
    (90, "counterparty", "europark", "Parkimine"),
    # tarkvara
    (110, "counterparty", "opencode", "Tarkvara"),
    # tehnika
    (120, "counterparty", "airobot", "Tehnika & seadmed"),
)


def _family_rules(family_names: Iterable[str]) -> list[Rule]:
    # Ainult vastaspoole nimi — muidu tabaks pereliikme nime ka selgitustes
    # (nt "Hooldajatoetus 120 - Mari Maasikas") ja varastaks tulurea.
    names: list[str] = []
    for name in family_names:
        folded = fold(str(name)).strip()
        if folded and folded not in names:
            names.append(folded)
    return [
        Rule(pattern=name, category="Ülekanne pereliikmega", field="counterparty", priority=5)
        for name in names
    ]


def default_rules(family_names: Iterable[str] = ()) -> list[Rule]:
    rules = _family_rules(family_names) + [
        Rule(pattern=pattern, category=category, field=field, priority=priority)
        for priority, field, pattern, category in _RULE_TABLE
    ]
    return sorted(rules, key=lambda r: (r.priority, r.pattern))


def normalize_pattern(pattern: str) -> str:
    """Normaliseeri muster, säilitades `*` metamärgi.

    Kasutaja kirjutab "K-Rauta" või "Kõrts", reeglina salvestub "k rauta"
    või "korts" — muidu ei sobi muster normaliseeritud sõnadega.
    """
    placeholder = "zzstar"
    text = pattern.replace("*", placeholder)
    text = fold(text).replace(placeholder, "*")
    return " ".join(text.split())


def _match_tokens(pattern: str, haystack: list[str]) -> bool:
    wanted = normalize_pattern(pattern).split()
    if not wanted or not haystack:
        return False
    for start in range(len(haystack) - len(wanted) + 1):
        window = haystack[start : start + len(wanted)]
        if all(_token_ok(w, h) for w, h in zip(wanted, window)):
            return True
    return False


def _token_ok(wanted: str, actual: str) -> bool:
    if wanted.endswith("*"):
        return actual.startswith(wanted[:-1])
    return wanted == actual


def rule_matches(rule: Rule, counterparty: str, description: str) -> bool:
    if rule.field == "counterparty":
        haystack = tokens(counterparty)
    elif rule.field == "description":
        haystack = tokens(description)
    else:
        haystack = tokens(counterparty) + tokens(description)
    return _match_tokens(rule.pattern, haystack)
