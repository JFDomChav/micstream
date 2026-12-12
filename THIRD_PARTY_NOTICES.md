# Avisos de terceros

MicStream distribuye su **código propio** bajo la licencia MIT (ver
[`LICENSE`](LICENSE)). El receptor de PC usa componentes de terceros con sus
propias licencias. Este archivo es un resumen; los textos completos de cada
licencia son los que gobiernan.

## Slint

- **Uso:** GUI del receptor de PC (`PC-Rust/crates/micstream-app`).
- **Versión:** Slint 1.16.1.
- **Titular:** SixtyFPS GmbH.
- **Licencia:** Slint Royalty-free Desktop, Mobile, and Web Applications
  License 2.0.
- **Atribución:** badge oficial **“Made with Slint”** en [`README.md`](README.md)
  y en las notas de release, enlazado a <https://slint.dev>.
- **Texto de la licencia:**
  <https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md>
- **Ámbito:** aplicación de escritorio; no es un sistema embebido.

La licencia Royalty-free 2.0 permite distribuir la aplicación de escritorio
siempre que se muestre el widget `AboutSlint` en un “Acerca de” accesible desde
el menú de nivel superior **o** el badge de atribución de Slint en una página
pública (preferiblemente la de descarga). MicStream usa la segunda opción:
el badge del README y de las releases.

## Opus

- **Uso:** decodificación de audio en el receptor de PC.
- **Componente:** libopus / Xiph.Org.
- **Licencia:** BSD 3-Clause.
- **Texto:** <https://opus-codec.org/license/>

## cpal

- **Uso:** salida de audio WASAPI en Windows.
- **Licencia:** Apache-2.0 OR MIT.
- **Repositorio:** <https://github.com/RustAudio/cpal>

## rusqlite

- **Uso:** perfiles del receptor (`profiles.db`).
- **Licencia:** MIT.
- **Repositorio:** <https://github.com/rusqlite/rusqlite>

## Crates de Rust

El receptor usa otros crates de Rust (serde, tracing, crossbeam, rtrb,
windows-sys, etc.). La lista completa y sus versiones exactas están en
`PC-Rust/Cargo.lock`; las licencias de cada crate se pueden consultar en su
metadato o con herramientas como `cargo metadata` / `cargo license`.

## VB-Cable (dependencia externa, no distribuida)

- **Producto:** VB-Cable, de VB-Audio.
- **Uso:** entrada de audio virtual del receptor en Windows.
- **No se redistribuye:** MicStream no incluye el instalador ni los drivers de
  VB-Cable; el usuario lo descarga e instala por su cuenta.
- **Licencia:** donationware. El uso profesional o empresarial puede requerir
  una licencia de VB-Audio.
- **Enlaces:** <https://vb-audio.com/Cable/> y
  <https://vb-audio.com/Services/licensing.htm>

No hay un aviso de licencia de VB-Cable que MicStream deba incluir por
redistribución, precisamente porque no lo distribuye. Si en el futuro se
empaqueta en un instalador, habría que revisar las condiciones de distribución
de VB-Audio.

## Android

- **Kotlin:** Apache-2.0.
- **APIs de Android:** `AudioRecord`, `MediaCodec`, `AudioTrack` y el resto de
  APIs del sistema no se redistribuyen; forman parte de Android.
- **Dependencias de test** (JUnit, Robolectric, AndroidX Test): solo se usan en
  los tests JVM/Robolectric y no se incluyen en el APK.

## Marcas y assets

- El logo de MicStream es un asset propio del proyecto.
- El badge “Made with Slint” es un asset de SixtyFPS GmbH y se usa únicamente
  para la atribución requerida por su licencia.
