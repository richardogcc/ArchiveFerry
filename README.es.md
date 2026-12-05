<img src="docs/brand/mark.svg" width="62" alt="ArchiveFerry">

# ArchiveFerry

**Migrate everything. Lose nothing. Verify everything.**
[English](README.md) · [Guía de Google Photos a UGREEN](docs/guides/ugreen-nas.md)

ArchiveFerry copia una exportación de Google Takeout a un directorio local o montado. La CLI experimental conserva las fotos, vídeos, JSON originales y archivos auxiliares. Registra cada entrada, incluso los nombres repetidos en un ZIP. Un trabajo privado de SQLite permite consultar la correspondencia entre origen, destino y SHA-256.

## Primera migración en macOS

1. Instala Git, las herramientas de línea de comandos de Xcode y Rust mediante rustup. Compila la CLI con las dependencias fijadas.

   ```sh
   git clone https://github.com/richardogcc/ArchiveFerry.git
   cd ArchiveFerry
   cargo install --locked --path crates/archiveferry-cli
   archiveferry doctor
   ```

2. Descarga todas las partes de **una exportación de una sola cuenta**. En este ejemplo los ZIP están en `~/Downloads/photos-export/`. Crea el directorio de destino y la carpeta local donde guardarás el trabajo.

   ```sh
   mkdir -p "$HOME/Pictures/Ferry" "$HOME/ArchiveFerry-jobs"
   job="$HOME/ArchiveFerry-jobs/primero"
   dest="$HOME/Pictures/Ferry"
   archiveferry plan --job "$job" --destination "$dest" --account familia "$HOME"/Downloads/photos-export/*.zip
   archiveferry report --job "$job"
   ```

   Puedes pasar las rutas de archivos TGZ o un directorio ya descomprimido. Indica los archivos comprimidos individualmente. Al seleccionar un directorio, sus archivos se copian tal cual. El plan lee y calcula los hashes de toda la exportación. Solo crea el directorio de trabajo local.

3. Revisa los conteos, asociaciones y rutas. Comprueba que hay espacio para todos los bytes previstos. Ejecuta y verifica.

   ```sh
   archiveferry migrate --job "$job"
   archiveferry verify --job "$job"
   archiveferry status --job "$job"
   archiveferry report --job "$job" --format sha256 > "$job/SHA256SUMS"
   (cd "$dest" && shasum -a 256 -c "$job/SHA256SUMS")
   ```

4. Si hay una interrupción, restablece los archivos y el montaje originales y ejecuta `archiveferry resume --job "$job"`. Los archivos ya publicados se releen. Un conflicto conserva el archivo existente y devuelve un código de error. Una interrupción abrupta puede dejar un archivo parcial oculto. Conserva el trabajo, la exportación original y una segunda copia verificada por separado.

## Interpretar los resultados

`Library` agrupa fotos y vídeos reconocidos por extensión. El año y el mes UTC proceden de una fecha de captura en un JSON inequívoco con nombre, directorio y título coincidentes. `Unknown-Date` agrupa fechas desconocidas. `Evidence` conserva JSON y auxiliares. El informe JSON Lines relaciona origen, ruta interna, ordinal, salida, hashes, decisión de asociación y estado. Los directorios vacíos quedan inventariados.

La copia conserva el contenido binario. Quedan pendientes la restauración embebida de más formatos y campos, reproducción validada de Live/Motion Photos, álbumes nativos, seguimiento incremental completo e interfaces web y de escritorio. Los permisos, atributos extendidos y fechas del sistema de archivos quedan fuera del formato de copia. Los informes pueden contener rutas privadas.

La opción `--consolidate-exact` de `plan` permite compartir una salida con idénticos bytes, cuenta, carpeta de año y mes y extensión. Cada entrada conserva sus relaciones e identidad lógica. Las firmas de formatos comunes también intervienen en la clasificación. Tras verificar, exporta `archiveferry catalog --job "$job" > "$job/catalog.jsonl"` para obtener los metadatos con procedencia y la membresía de carpetas con un único marcador de álbum. Para resolver un conflicto usa los ID reales del informe con `archiveferry resolve --job "$job" --sidecar 12 --media 8`. La revisión conserva la ruta de publicación ya planificada.

Si tienes ExifTool 13.x y un JPEG baseline compatible sin EXIF, puedes restaurar la fecha de captura después de verificar la asociación con su JSON. Ejecuta `archiveferry restore-date --job "$job" --media 8` sustituyendo 8 por el ID real de la foto. Obtendrás otra copia en `Derivatives` con fecha y zona UTC. La CLI relee las etiquetas y compara todos los bytes salvo el segmento EXIF añadido. El original y la copia de `Library` se conservan. Consulta las decisiones con `archiveferry audit --job "$job"`.

Para desinstalar usa `cargo uninstall archiveferry`. Conserva los trabajos para futuras verificaciones. Consulta el [estado de las pruebas](docs/development/STATUS.md), las [limitaciones y recuperación](docs/guides/verification.md), el [análisis de alternativas](docs/research/competitive-analysis.md) y la [licencia Apache-2.0](LICENSE).

Los mantenedores pueden crear y probar el paquete del equipo con `just release-dry-run`. [Procedimiento de publicación local](docs/development/releasing.md)

[Matriz de compatibilidad](docs/development/compatibility.md) · [GitHub Releases](https://github.com/richardogcc/ArchiveFerry/releases)

[Comparación con GPTH Neo y prueba de almacenamiento con 10.000 entradas](benchmarks/README.md)

Probamos la migración SMB desde macOS a Samba en Docker, incluida la reanudación, una copia JPEG con fecha EXIF y la comprobación de hashes desde el servidor. Si el recurso requiere publicación por copia exclusiva, espera a que termine la verificación antes de indexar Library. Sigue pendiente la validación en un NAS físico.
