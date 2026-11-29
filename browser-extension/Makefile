# Developer targets for the meeting speaker extension. Nothing here is
# needed to use it: packages install extension/ as it is.

CHROMIUM ?= chromium
LOGS ?= $(HOME)/.cache/voxtype-140/speaker-extension

.PHONY: test test-unit test-headless zip icons clean

test: test-unit test-headless

# Manifest, store zip and stub host checks, then the detector cases.
test-unit:
	python3 -m unittest discover -s tests -p 'test_*.py'
	python3 tests/run_unit.py --chromium $(CHROMIUM)

# The whole chain in headless Chromium against the fixture pages.
test-headless:
	python3 tests/run_headless.py --chromium $(CHROMIUM) --work $(LOGS)/headless

# The upload for the Chrome Web Store, in dist/.
zip:
	scripts/build-zip.sh

icons:
	scripts/render-icons.sh

clean:
	rm -rf dist
