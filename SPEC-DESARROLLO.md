# Especificación de continuación de JS UltraRig Virtual

Actualización del 24 de diciembre de 2026. Documento de investigación y criterios de aceptación, no declaración de funcionalidades implementadas. Mantener el proyecto privado y tomar v0.2.0 como referencia. El destino sigue siendo un Acer Intel con aproximadamente 8 GB, Windows 11 x64 y M-Audio AIR 192 (variante pendiente de confirmar). Entrega única portable, pruebas físicas en ese Acer al final, sin Mac. Prioridad de fidelidad al UltraRig Alpha 14.1 auténtico y equilibrio entre estabilidad, calidad y latencia.

El [informe del 26 de diciembre](lab/README.md) actualiza los resultados del perfil experimental y la ruta de audio. Se conserva la referencia histórica a continuación.

## Evidencia que no debe perderse

- [RESULTADOS.txt](RESULTADOS.txt) y [src/boot.rs](src/boot.rs) registran los experimentos ya realizados. Revisarlos antes de alterar el cargador.
- FM-1 V015 con el estado de arranque preparado alcanza ambos núcleos y 16 mitades de DMA. V099 de Tank-G V2 alcanza 99.997.015 instrucciones de CPU0 y 1.212.479 de CPU1 sin reinicios y sin DMA observado. UltraRig 14.1 termina con UnknownInstruction en 0x02000126 después de tres instrucciones aparentes. El JIT compiló cero instrucciones en esta última prueba. No se confirmó que esas tres instrucciones sean código auténtico.
- El estado de fábrica no basta para cargar una partición de aplicación. Priorizar el contrato de arranque y la validez de la representación ejecutable. La entrada de V099 es una hipótesis para UltraRig. No asumir que falta un opcode, ni ampliar un decodificador a partir de datos no confirmados como código.
- UltraRig utiliza el SDK WL82, FreeRTOS y periféricos específicos; el firmware y el editor son propietarios. No redistribuirlos, no modificar ni eludir protecciones. Obtener del autor una imagen o interfaz de simulación autorizada, su punto de entrada, mapa de memoria, estado inicial, requisitos de placa y especificaciones de E/S. Si no se dispone de ello, el motor auténtico permanece pendiente de verificación.
- La documentación de Alpha 14 confirma 48 kHz, USB audio de 24 bits con salida seca/procesada, edición independiente, MIDI y hasta 16 bloques por sonido. La publicidad de reamp no confirma una entrada de audio USB al DSP; verificar el sentido de los flujos y el formato del ADC. El FM-1 modela una placa de sintetizador; su DMA de salida y sus ADC de perillas no demuestran una entrada de guitarra.
- El código v0.2.0 enumera ASIO y mide una entrada durante cinco segundos. No hay salida ASIO ni puente de audio bidireccional. El monitor MIDI no controla presets. No hay motor de efectos, editor ni persistencia de presets validados.

## Alcance de una implementación integrada

| Área | Tarea y comprobación |
|---|---|
| Arranque e ISA | Cargar únicamente una imagen ejecutable autorizada y documentada, validar formato e identidad. Comparar estados y contadores del intérprete y el JIT con fixtures de código abierto o propios de prueba. Registrar la primera divergencia. Confirmar scheduler, CPU1 y estado estable antes de declarar arranque. |
| Perfil Tank-G | Mapas separados de placa y SoC. Verificar RAM, flash, temporizadores, interrupciones, GPIO, configuración de reloj, watchdog, DMA y periféricos. La ausencia de DMA en V099 requiere investigación independiente. No inventar respuestas de hardware para aprobar una prueba. |
| DSP y aceleradores | Inventario de operaciones efectivamente necesarias con documentación y fixtures autorizados. Reusar las unidades HW DSP/EQ/SRC ya modeladas; comparar precisión, saturación, redondeo, estados y entrega de IRQ con referencias. Optimizar kernels equivalentes y JIT x64 sólo después de verificar resultados. |
| Audio bidireccional | Interfaz de procesamiento por bloques desacoplada de ASIO y editor. ADC/entrada del instrumento -> DSP real -> DAC/salida estéreo. Confirmar formato y reloj de cada periférico. Usar fixtures numéricas no musicales (silencio, impulso, rampas, constantes) y DI del usuario cuando la aporte. Contar muestras, detectar clips y desbordes, comprobar bypass y respuesta del motor. |
| Tiempo real | Ampliar azo/ASIO a entrada y salida sincronizadas; preasignar búferes y usar colas acotadas de audio/control. El callback no realiza E/S de disco, red, esperas ni asignaciones. Validar desconexiones, cambios de frecuencia, inicio/parada, desbordamiento y recuperación con salida silenciosa segura. Seleccionar canal Hi-Z, par estéreo y tamaños admitidos por el driver. |
| Persistencia | Estado por versión y perfil, archivos locales con guardado atómico y respaldo. Carga de los formatos/presets NAM A2-Lite e IR que admita el firmware auténtico mediante interfaz autorizada. Una caída no debe destruir el último estado válido. |
| Editor y MIDI | Reusar el editor oficial sin cambios si su transporte está documentado y autorizado. Determinar si admite conexión local virtual sin driver externo. Validar puerto/handshake, lectura y escritura autorizadas, cambio de presets/escenas y sincronización bidireccional. Si no es compatible, usar controles propios de diseño distinto sólo con protocolo autorizado. MIDI CC/PC y red local opcional, con acceso local por defecto. |
| Empaquetado | Rust y dependencia fm1-emu fijados, Cargo.lock, compilación reproducible Windows x64, avisos de licencias, SHA-256, ZIP portable, código privado. No incluir firmware o presets propietarios. Conservar README y resultados. |

Diagrama de módulos (conceptual, no implementado).

```mermaid
flowchart TD
  A["M-Audio ASIO"] --> B["Entrada y salida de audio"]
  B --> C["ADC / DAC virtuales"]
  C --> D["UltraRig autorizado"]
  D --- E["CPU, DSP y periféricos"]
  F["Editor y MIDI"] --> G["Transporte autorizado"]
  G --> D
  D --- H["Estado persistente"]
```

## Medición y límites

48 kHz es la frecuencia inicial acordada. Los períodos de bloque de 64/128/256 muestras son 1,33/2,67/5,33 ms por entrega; la latencia física ida y vuelta incluye conversores, driver, colas y DSP. Empezar por 128 o el tamaño preferido del controlador, con 64 si es estable. Objetivo de aceptación propuesto: ida y vuelta física <= 15 ms, ideal <= 10 ms, sin interrupciones observadas en una sesión de 30 min con cadena representativa y cambios de escena. Son objetivos sujetos al Acer, no resultados. Registrar máxima latencia de callback, percentiles, número de underruns/overruns, carga de CPU y memoria, tiempo de recuperación y versión del controlador. Verificar por loopback físico al final.

Los límites de un firmware incluyen capacidad de CPU, RAM/direcciones y constantes internas. La RAM y la potencia del portátil no amplían automáticamente la memoria direccionable del invitado ni la cantidad máxima de efectos, capturas y presets. Primero lograr fidelidad con los límites originales. Luego, optimizar la emulación en el host; cualquier ampliación de estructuras o límites de UltraRig exige colaboración y permiso del autor.

## Método para ahorrar repetición

- Consolidar una sola entrega, con dependencias técnicas internas. No pedir aprobaciones por cada componente.
- Conservar referencias y hashes, revisión del emulador, comandos, casos, tiempos, logs y motivo de fallo. Usar pruebas de regresión dirigidas cuando cambia un módulo; ejecutar toda la batería al validar una candidata final.
- Preparar fixtures sintéticas que no dependan de firmware externo y ejecutar controles de firmware sólo cuando aporten evidencia nueva. Convertir fallos demostrados en pruebas automatizadas. No diagnosticar otra vez resultados ya documentados.
- Mantener dos niveles de pruebas: tests unitarios/integración offline, y una única sesión física final con Acer y AIR 192 (driver oficial, modelo exacto, medición de latencia y estabilidad).
- Automatizar, cuando se implemente, un comando de validación que genere un informe legible y JSON con identificación del build, huellas, etapas alcanzadas, métricas y fallos. Una prueba que reproduce el bloqueo de UltraRig se considera regresión verificada, jamás arranque exitoso.
- Puede desarrollarse en este mismo esfuerzo la infraestructura independiente del firmware (transporte PCM, pruebas, persistencia, diagnóstico). No declarar terminado el producto ni construir una segunda interfaz completa hasta tener un motor auténtico utilizable. Si la información autorizada no existe, documentar el impedimento y solicitarla antes de gastar esfuerzo en hipótesis repetidas.

## Referencias públicas consultadas

- [UltraRig Alpha 14.1](https://github.com/manuaguirre9/ultrarig/releases/tag/alpha14.1), [NOTICE](https://github.com/manuaguirre9/ultrarig/blob/main/NOTICE.md), [licencia](https://github.com/manuaguirre9/ultrarig/blob/main/LICENSE.md).
- [Características y audio USB de UltraRig](https://ultrarig.app/es/).
- [Documentación stock de fm1-emu](https://github.com/joakimeriksson/fm1-emu/blob/master/docs/stock-firmware.md), [código y arquitectura](https://github.com/joakimeriksson/fm1-emu), [releases](https://github.com/joakimeriksson/fm1-emu/releases).
- [Audio de FM-1](https://fm1-dev.github.io/wiki/Audio-Output.html), [cadena de arranque](https://fm1-dev.github.io/wiki/Boot-Chain-and-Bootloaders.html), [controles de placa](https://fm1-dev.github.io/wiki/Controls.html).
- [Compatibilidad oficial M-Audio Windows 11](https://support.m-audio.com/en/support/solutions/articles/69000810071-m-audio-windows-11-compatibility).
