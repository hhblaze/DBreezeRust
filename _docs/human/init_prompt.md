Итак мы находимся в папке "D:\VS\DBreezeRealm\DBreezeRust" здесь мы создадим проект на Rust который будет клоном DBreeze из .NET8. Прототип лежит здесь "D:\VS\DBreezeRealm\DBreeze" и мы будем воспроизводить public interface of this DBreeze "D:\VS\DBreezeRealm\DBreeze\DBreeze.Net8".

На выходе мы хотим получить:
- сборки Rust библиотек для Win-X64-AMD AMD-Linux-X64 ARM-X64-Linux-X64 подписаные ключом, которые тв расположишь в новом файле в папке на уровень выше "D:\VS\DBreezeRealm\Keys"
- полносьтю совместимый формат файлов (созданное на Rust читается в .net8 и раоборот)
- весь public interface набор - select/Select ranges, inserts updates...CRUD, TextSearch, VectorEngine etc, read "D:\VS\DBreezeRealm\DBreeze\Documentation\LLM\DBreeze_skill.md" и такой же skill file мы должны получить для Rust библиотеки.
- Ты super-senior-dev поэтому твой код high-load-performant-high speed-memory friendly. Ты делвешь benchmarks, покрываешь всё тестами и несколько раз обдумываешь архитектурные решения.
- Реализация DBreeze может быть свободной, но публичный интерфейс, функциональность и формат файлов - должны совпадать.
- Ты не изменяшь проект .NET8, но если видишь баги или не оптимальности запиши куда-нибудь и сообщи, мы это рассмотрим в отдельно порядке.