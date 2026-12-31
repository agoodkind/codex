UV := uv run --directory .. --project fork --locked --group dev

.PHONY: check fmt

check:
	ruby release/cache_test.rb
	$(UV) ruff format --check fork
	$(UV) ruff check fork
	$(UV) mypy --config-file fork/pyproject.toml fork
	$(UV) basedpyright --project fork fork
	$(UV) python -m unittest discover -s fork

fmt:
	$(UV) ruff check --fix fork
	$(UV) ruff format fork
