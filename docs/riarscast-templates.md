# Plantillas para lo que ven los oyentes

Una plantilla da el mismo aspecto a la página de los oyentes, a los tres widgets y a las páginas públicas que vengan después, como la de los podcasts. Hay 50 en `riarscast-web/templates/`, una por archivo.

## Elegir y personalizar

En la consola, **Emisión ▸ Página y widgets**, con el permiso **Usuarios**. Se elige una plantilla y, en **Personalizar**, se cambia lo que se quiera. La vista previa cambia al momento; los oyentes lo ven al pulsar **Guardar**. **Guardar en un archivo** saca el estilo para otra emisora o para compartirlo, y **Abrir un archivo** lo trae.

## Crear una plantilla

1. Diséñala en la consola y pulsa **Guardar en un archivo**, o copia una de `riarscast-web/templates/`.
2. Ponle un nombre en `name` (40 letras como mucho; no se traduce) y guárdala en esa carpeta como `<nombre>.json`, en minúsculas y sin acentos.
3. Comprueba que cumple las reglas: `node scripts/check-templates.mjs`. CI lo comprueba también.
4. `npm run panel:build` la mete en `templates.json`, y aparece en la consola al reiniciar RIARSCast.

```json
{
  "name": "Llevant",
  "ground": "#fbe8e4",
  "accent": "#ee4b2b",
  "second": "#3fa678",
  "layout": "center",
  "pattern": "fade",
  "title": "oldstyle",
  "text": "humanist",
  "weight": "regular",
  "letters": "normal",
  "corners": "full",
  "border": "none",
  "logo": "circle",
  "button": "circle",
  "motion": "spin"
}
```

### Los tres colores

| Campo | Dónde va |
|---|---|
| `ground` | El fondo |
| `accent` | El botón, las barras y el centro del disco |
| `second` | El dibujo del fondo, la mitad de `split` y la franja de `band` |

**La regla: `accent` y `second` son complementarios.** Se mide en la rueda de los pintores, donde el rojo está frente al verde, el naranja frente al azul y el amarillo frente al violeta; se admiten 12 grados de desvío. El fondo es neutro (blanco, negro, gris o un papel apenas teñido) o un tono de uno de los dos.

No hay que elegir más colores. Los textos, los paneles, los bordes y la fuerza del dibujo se calculan (`colours` en `src/web/look/style.ts`) para que todo texto tenga un contraste de 4,5 o más con lo que tiene detrás. Al personalizar, **Mantenerlos complementarios** mueve los otros dos colores cuando se cambia uno. Se puede quitar: la regla obliga a las plantillas de la carpeta, no a cada emisora.

### Las listas

| Campo | Valores |
|---|---|
| `layout`: distribución | `center`, `side` (logotipo al lado), `poster` (el título de la canción, enorme), `card` (tarjeta), `split` (dos mitades), `band` (franja) |
| `pattern`: dibujo del fondo | `plain`, `fade`, `stripes`, `lines`, `dots`, `grid`, `checks`, `rays`, `rings`, `scales`, `slope`, `blocks` |
| `title`, `text`: letra | `system`, `humanist`, `geometric`, `grotesque`, `condensed`, `rounded`, `oldstyle`, `didone`, `slab`, `mono`, `typewriter`, `poster`, `hand` |
| `weight`: grosor | `regular`, `medium`, `heavy` |
| `letters` | `normal`, `capitals` |
| `corners`: esquinas | `square`, `soft`, `round`, `full` |
| `border`: borde | `none`, `line`, `thick`, `shadow` |
| `logo` | `plain`, `circle`, `vinyl` (un disco), `arch`, `tilt` |
| `button`: botón | `solid`, `outline`, `circle` |
| `motion`: mientras suena | `still`, `spin` (gira el logotipo si es `circle` o `vinyl`), `bars` |

Las letras son las que ya tiene cada aparato: no se descarga nada de fuera, y por eso la misma plantilla puede verse algo distinta en un móvil y en un ordenador. Quien pide menos movimiento en su sistema no ve moverse nada.

En los widgets, `card` conserva `split` y `band`, y las demás distribuciones quedan centradas; en `bar` y `now` solo cuentan los colores, la letra, el dibujo y las formas.

## Añadir una opción nueva

1. El valor, en `CHOICES` de `src/web/look/style.ts` y de `crates/riarscast/src/store/pages.rs`. Una prueba falla si no coinciden.
2. Su CSS, en `src/web/look/style.css` (letras y dibujos) o `riarscast-web/player/player.css` (lo demás).
3. Su miniatura, en `src/web/look/thumb.css`.

## Una página pública nueva

Importa `style.css` y llama a `dress(elemento, estilo)`. Pone los colores como variables (`--ground`, `--text`, `--soft`, `--panel`, `--accent`, `--on-accent`, `--second`, `--on-second`, `--line`…) y un atributo `data-` por cada lista. No debe usar ningún otro color.

## Seguridad

El servidor guarda el estilo solo si tiene esos campos exactos, colores `#rrggbb` y valores de las listas (`Style::validate`). No admite CSS, direcciones ni nombres de letra libres. La página lo comprueba otra vez y solo acepta un estilo de prueba de la ventana que la contiene si es de la misma dirección.

El estilo está en `station_pages.style` (esquema 22). Las páginas de antes conservan su fondo y su color.
