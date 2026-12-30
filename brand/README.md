# Jnana brand kit

- [`BRAND.md`](BRAND.md): the guide in short (mark, colour, type, voice, usage, files).
- [`guide.html`](guide.html): the full visual guide, every asset in light and dark mode.
- `logo/`, `icons/`, `web/`, `applications/`, `palette/`: the files.
- `source/build.py`: regenerates the kit from the approved mark (`python3 brand/source/build.py`;
  needs `fonttools`, `Pillow`, Node and Playwright). The README header, the social preview and `web/`
  are not rebuilt (the product page starts from scratch).
