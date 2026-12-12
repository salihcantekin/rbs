# RBS Product Site

Static early-distribution landing page for Rust Broadcasting Software (`site/`).

## Design & Portability

- **Zero build step**: plain semantic HTML, CSS using RBS design tokens ([`crates/rbs-ui/tokens.toml`](../crates/rbs-ui/tokens.toml)), and dependency-free JavaScript.
- **Subpath and root portable**: every asset URL is relative (`./assets/...`), so the folder works unchanged under a GitHub Pages project URL (`/rbs/`) and on a dedicated root domain later.
- **Localisation**: default markup is English ([ADR-0011](../docs/adr/0011-english-only-repository.md)); Turkish strings live in [`i18n.js`](i18n.js) and switch via the `EN | TR` control or `?lang=tr`.

## Preview Locally

```sh
python3 -m http.server -d site 8080
```

Then open `http://localhost:8080`.

## Deploying

- **GitHub Pages**: in repository *Settings > Pages*, set **Source** to **GitHub Actions**. [`.github/workflows/pages.yml`](../.github/workflows/pages.yml) deploys `site/` only when files under `site/` change on `main` (or when run manually), without compiling the Rust workspace.
- **Moving to another host**: upload or point your static host (Cloudflare Pages, Netlify, Nginx, S3) directly at the `site/` directory with no build command.
