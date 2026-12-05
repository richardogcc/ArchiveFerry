<img src="docs/brand/mark.svg" width="62" alt="ArchiveFerry">

# ArchiveFerry

**Migrate everything. Lose nothing. Verify everything.**

[![Licencia: Apache-2.0](https://img.shields.io/badge/Licencia-Apache--2.0-133b42.svg)](LICENSE) [![Prerelease](https://img.shields.io/badge/Versi%C3%B3n-v0.1.0--alpha.3-1d7a6e.svg)](https://github.com/richardogcc/ArchiveFerry/releases)

[English](README.md) · [Inicio rápido](docs/guides/getting-started.md) · [Guía Google Photos → UGREEN NAS](docs/guides/ugreen-nas.md) · [Referencia CLI](docs/guides/cli-reference.md) · [Matriz de compatibilidad](docs/development/compatibility.md) · [Roadmap](ROADMAP.md)

Motor open-source en Rust, privado y multiplataforma para migrar, restaurar, organizar, deduplicar y verificar bibliotecas multimedia. Soporta Google Takeout (ZIP, TGZ y carpetas), bibliotecas locales y Apple Photos en modo de solo lectura hacia discos locales, NAS montados (UGREEN, Synology, QNAP, TrueNAS), SFTP e Immich, conservando originales intactos y verificación independiente por SHA-256.

## Tabla de contenidos

- [Principios de preservación](#principios-de-preservación)
- [Funcionalidades implementadas](#funcionalidades-implementadas)
- [Instalación](#instalación)
- [Inicio rápido (CLI)](#inicio-rápido-cli)
- [Interfaz Web, Docker y Escritorio](#interfaz-web-docker-y-escritorio)
- [Documentación](#documentación)
- [Desarrollo y verificación local](#desarrollo-y-verificación-local)
- [Licencia e independencia](#licencia-e-independencia)

## Principios de preservación

- **Origen inmutable:** las exportaciones nunca se modifican ni eliminan.
- **Cero pérdidas silenciosas:** toda entrada (fotos, vídeos, JSON, álbumes, auxiliares y cuarentena) queda contabilizada en SQLite local privado.
- **Sin ambigüedades silenciosas:** los sidecars ambiguos o en conflicto nunca se aplican automáticamente; se revisan desde CLI (`conflicts`, `resolve --interactive`), Web o Escritorio.
- **Sin sobrescrituras accidentales:** staging `.partial`, verificación SHA-256 antes y después de publicar, renombrado no-clobber (o copia exclusiva con diario en SMB) y validación de identidad de montaje (`dev:ino`).
- **Privacidad local:** cero telemetría, cero suscripciones y cero CI/CD remoto. Los informes admiten anonimización con `--redact`.

## Funcionalidades implementadas

- **Lectura directa sin descomprimir todo:** ZIP (`STORE`/`DEFLATE`), TGZ/TAR.GZ (incluyendo PAX `size` > 8 GiB, `hdrcharset`, xattrs y cabeceras globales), carpetas y `.photoslibrary/originals/` en solo lectura.
- **Reconciliación indexada de Google Takeout:** coincidencia exacta, normalización Unicode NFC/NFD para macOS (`exact-unicode`), truncamientos `.supplemental-meta*.json`, sufijos numerados `(1)`, truncamiento a 46 caracteres y detección de `metadata.json` modernos de álbumes.
- **Restauración de metadatos e inspección:** proceso persistente de ExifTool (`restore-batch`) que preserva metadatos válidos y restaura fechas EXIF/QuickTime, GPS no nulo, descripción, título y favoritos en `Derivatives/`; sidecars `export-xmp` para RAW y Motion Photos; parejas Live Photo e inspección opcional con `ffprobe` (`inspect`).
- **Deduplicación, álbumes e incremental:** `--consolidate-exact` no destructivo, similitud perceptual dHash opcional (`dedup --perceptual`), manifiestos dedicados `Albums/` (`export-albums`), y migraciones incrementales (`plan --previous-job`, `diff` sin borrar automáticamente en destino).
- **Informes auditables:** `jsonl`, `sha256`, `csv` (protegido contra inyección de fórmulas), `markdown` y `html` autónomo (escapado contra XSS), con opción `--redact`.
- **Tres interfaces sobre el mismo motor Rust:** CLI autónoma (`archiveferry`), servidor web local autenticado (`archiveferry-server` + React/TypeScript) y aplicación de escritorio Tauri v2 (`apps/desktop`) bilingüe (EN/ES) con modo claro/oscuro.

## Instalación

### Desde GitHub Releases (macOS ARM64, Linux ARM64/AMD64)

Descarga el paquete y su archivo `.sha256` en [GitHub Releases](https://github.com/richardogcc/ArchiveFerry/releases) y verifica el hash antes de descomprimir:

```sh
shasum -a 256 -c archiveferry-0.1.0-alpha.3-aarch64-apple-darwin.sha256
tar -xzf archiveferry-0.1.0-alpha.3-aarch64-apple-darwin.tar.gz
```

Los paquetes publicados no están firmados digitalmente. No desactives las protecciones del sistema operativo; compila desde el tag auditado si tu política exige binarios firmados.

### Compilación desde código fuente

Requiere Rust `1.96.0` (fijado en `rust-toolchain.toml`). Herramientas opcionales: `exiftool` (12.x+), `ffprobe`, `ffmpeg`.

```sh
git clone https://github.com/richardogcc/ArchiveFerry.git
cd ArchiveFerry
cargo install --locked --path crates/archiveferry-cli
archiveferry doctor
```

Para desinstalar: `cargo uninstall archiveferry`. Para comprobar nuevas versiones manualmente sin telemetría: `archiveferry check-update`.

## Inicio rápido (CLI)

```sh
mkdir -p "$HOME/ArchiveFerry-jobs" "$HOME/Pictures/Ferry"
job="$HOME/ArchiveFerry-jobs/primero"
dest="$HOME/Pictures/Ferry"

archiveferry plan --job "$job" --destination "$dest" --account familia --template year-month "$HOME"/Downloads/takeout-*.zip
archiveferry status --job "$job"
archiveferry conflicts --job "$job"
archiveferry migrate --job "$job" --profile balanced --progress
archiveferry verify --job "$job" --workers 2
archiveferry export-albums --job "$job" --mode manifests
archiveferry restore-batch --job "$job"
archiveferry report --job "$job" --format html > "$job/informe.html"
archiveferry report --job "$job" --format sha256 > "$job/SHA256SUMS"
(cd "$dest" && shasum -a 256 -c "$job/SHA256SUMS")
```

## Interfaz Web, Docker y Escritorio

- **Web local:** compila `apps/web` (`just web-build`) y arranca `archiveferry-server --allow-root /imports --allow-root /destination --allow-root /state --static-dir apps/web/dist` en `http://127.0.0.1:8787`.
- **Docker CLI y Web:** consulta la [guía de Docker](docs/guides/docker.md) y [docker-compose.yml](docker-compose.yml).
- **Escritorio (Tauri v2):** reutiliza `apps/web` directamente sobre `archiveferry-core`. Verificación local con `just desktop-check`.

## Documentación

- Guías de uso: [Inicio rápido](docs/guides/getting-started.md) · [Google Takeout](docs/guides/google-takeout.md) · [UGREEN NAS](docs/guides/ugreen-nas.md) · [Synology](docs/guides/synology.md) · [QNAP](docs/guides/qnap.md) · [TrueNAS](docs/guides/truenas.md) · [Immich](docs/guides/immich.md) · [Docker](docs/guides/docker.md) · [macOS](docs/guides/macos.md) · [Windows](docs/guides/windows.md) · [Linux](docs/guides/linux.md)
- Guías avanzadas: [Recuperación de metadatos](docs/guides/metadata-recovery.md) · [Deduplicación](docs/guides/deduplication.md) · [Migraciones incrementales](docs/guides/incremental-migrations.md) · [Verificación](docs/guides/verification.md) · [Recuperación ante desastres](docs/guides/disaster-recovery.md) · [Configuración](docs/guides/configuration.md) · [Referencia CLI](docs/guides/cli-reference.md) · [Problemas comunes](docs/troubleshooting/common-issues.md)
- Arquitectura e investigación: [Visión general](docs/architecture/overview.md) · [Modelo de datos](docs/architecture/data-model.md) · [Motor de migración](docs/architecture/migration-engine.md) · [Modelo de seguridad](docs/architecture/security-model.md) · [Análisis competitivo](docs/research/competitive-analysis.md) · [Benchmarks](benchmarks/README.md)

## Desarrollo y verificación local

No existe CI/CD ni GitHub Actions. Todas las validaciones se ejecutan en local:

```sh
just check          # rustfmt + clippy -D warnings
just test           # 26 tests unitarios en Rust + 28 tests E2E en Python
just build          # compilación release fijada (CLI + servidor web)
just web-build      # TypeScript + Vite para la interfaz compartida
just desktop-check  # verificación de la app de escritorio Tauri v2
just audit          # cargo-deny + gitleaks
just release-dry-run
```

Consulta [Compilación](docs/development/building.md), [Testing](docs/development/testing.md), [Crear adaptadores](docs/development/creating-adapters.md), [Publicación local](docs/development/releasing.md), [Estado](docs/development/STATUS.md) y [Contexto IA](docs/development/AI_CONTEXT.md).

## Licencia e independencia

El código propio está licenciado bajo [Apache License 2.0](LICENSE). Consulta [NOTICE](NOTICE) y [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). ArchiveFerry es un proyecto open-source independiente sin afiliación oficial con Google, Apple, UGREEN, Synology, QNAP, TrueNAS ni Immich.
