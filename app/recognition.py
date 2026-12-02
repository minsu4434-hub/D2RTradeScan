"""Experiment adapters use the V2 OCR pipeline unchanged after raw OCR."""
from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class Box:
    x: int
    y: int
    width: int
    height: int


@dataclass(frozen=True, slots=True)
class Word:
    bounding_rect: Box


@dataclass(frozen=True, slots=True)
class Line:
    text: str
    words: tuple[Word, ...]
