# Google Photos → UGREEN NAS

## A. Ordenador con un recurso SMB montado

1. Abre Google Takeout. Desmarca los productos, selecciona Google Photos y revisa los álbumes incluidos. Elige exportación única, ZIP o TGZ y tamaño por parte. Descarga todas las partes y guárdalas intactas. Compara los nombres con la lista de descarga. ArchiveFerry puede comprobar las partes recibidas. Para detectar una parte nunca descargada necesitas esa lista u otro inventario independiente. [Ayuda de Google](https://support.google.com/photos/answer/3024190)
2. En UGOS Pro abre **Control Panel → File Service → SMB**, activa el servicio y aplica el cambio. Concede a tu cuenta acceso de escritura a una carpeta compartida dedicada. En Finder usa **Ir → Conectarse al servidor** con `smb://nombre-del-nas/recurso`. La documentación del fabricante identifica el firmware 1.21.0.0190. Las etiquetas pueden variar. [Guía SMB del fabricante](https://support.ugnas.com/detail/article/en-US/78)
3. Abre el recurso desde Finder y crea dentro el directorio de destino. Comprueba el montaje con `mount`. Evita crear la ruta del recurso mediante un script cuando esté desconectado. Guarda SQLite en el Mac. Instala la CLI siguiendo el [README en castellano](../../README.es.md) y ejecuta `archiveferry doctor`.
4. Sustituye las rutas por las tuyas. El destino debe existir. El trabajo debe ser nuevo y su directorio padre debe existir.

   ```sh
   mkdir -p "$HOME/ArchiveFerry-jobs"
   job="$HOME/ArchiveFerry-jobs/nas-01"
   dest="/Volumes/Media/ArchiveFerry"
   archiveferry plan --job "$job" --destination "$dest" --account familia "$HOME"/Downloads/photos-export/*.zip
   archiveferry report --job "$job"
   archiveferry migrate --job "$job"
   archiveferry verify --job "$job"
   archiveferry report --job "$job" --format sha256 > "$job/SHA256SUMS"
   (cd "$dest" && shasum -a 256 -c "$job/SHA256SUMS")
   ```

5. Revisa en el informe cada auxiliar, huérfano o conflicto. Abre una muestra de fotos, vídeos y pares en el visor que vayas a utilizar. Configura el alcance de carpetas en Photos para indexar solo **Library**. Crea manualmente los álbumes nativos que necesites. La guía oficial consultada describe la gestión desde la aplicación. La integración con una API pública de álbumes queda pendiente de verificación. [UGREEN Photos](https://support.ugnas.com/detail/article/en-US/916)
6. Si se detiene, consulta `archiveferry status --job "$job"`, restablece el mismo montaje y ejecuta `archiveferry resume --job "$job"`. Si cambió su identidad, prepara otro plan después de comprobar el montaje. Empieza cada exportación posterior en un trabajo nuevo. Las partes con nombres o rutas diferentes pueden producir copias adicionales. Conserva el origen hasta disponer de una segunda copia verificada. RAID por sí solo no proporciona esa copia.

## B. Docker CLI en un host compatible

Necesitas Docker con Compose, el código de ArchiveFerry y tres directorios disjuntos ya creados. La cuenta del contenedor necesita leer las entradas y escribir en destino y estado. Elige un volumen local persistente para SQLite. El ejemplo usa directorios de muestra. Ajusta UID y GID a una cuenta sin privilegios con acceso a los tres.

```sh
export AF_INPUT=/data/Imports AF_DEST=/data/Ferry AF_STATE=/data/State
export AF_UID="$(id -u)" AF_GID="$(id -g)"
docker compose build
docker compose run --rm archiveferry doctor
docker compose run --rm archiveferry plan --job /state/primero --destination /destination --account familia /imports/part-01.zip /imports/part-02.zip
docker compose run --rm archiveferry report --job /state/primero
docker compose run --rm archiveferry migrate --job /state/primero
docker compose run --rm archiveferry verify --job /state/primero
```

Conserva las mismas rutas internas entre ejecuciones. Haz el respaldo del estado cuando todos los comandos hayan terminado. El contenedor ejecuta la CLI bajo demanda. La interfaz web, la certificación de modelos UGREEN y las pruebas de desconexión de un NAS real siguen pendientes.

### Evidencia de SMB

La prueba reproducible usa el cliente SMB de macOS contra Samba dentro de Docker, en la interfaz de bucle local. La CLI verificó originales y una copia con fecha restaurada. El servidor comprobó de forma independiente los tres SHA-256. Ejecuta `sh tests/smb/macos.sh` desde el repositorio tras compilar con `just build` e instalar ExifTool 13.x. Se prueban las operaciones del sistema de archivos. El modelo UGREEN, la versión concreta de UGOS y la indexación en Photos requieren una prueba en hardware.

Algunos recursos rechazan el renombrado atómico sin sustitución. La CLI puede necesitar espacio para dos copias del archivo más grande durante la publicación. El nombre final puede ser visible antes de terminar. Espera al resultado de verify antes de indexar Library. Deja el archivo oculto de bloqueo en su sitio.
