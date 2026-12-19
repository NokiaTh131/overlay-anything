# Test fixtures

`wiki/*.wikitext` are **hand-written imitations** of Stardew Valley Wiki pages,
modelled on the wiki's template style from memory. stardewvalleywiki.com was not
reachable from the environment the pipeline was written in, so the real
wikitext has not been seen. Facts in them are illustrative test data, not a
source for the pack. Re-check the extractors against live wikitext (fetch a few
pages into `cache/wiki/` and compare) before trusting wiki_api facts.

`wiki/api-*.json` imitate MediaWiki API responses (`formatversion=2`).
`llm/*.json` are canned LLM outputs for the LLM-validation tests.
