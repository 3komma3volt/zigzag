; ZigZag's own installer text (zh_Hans), after Inno Setup's (installer.iss).
; UTF-8 with a byte order mark: Inno Setup needs it.
; Inno Setup has no Simplified Chinese of its own, so this one's wizard
; text is Default.isl's English, and so were its name and language ID:
; the language list showed "English" twice and Windows' own English could
; pick this one (0.1.20 installed as Chinese for English users). Its own
; name and ID, below, keep it apart from English.
[LangOptions]
; 简体中文
LanguageName=<7B80><4F53><4E2D><6587>
LanguageID=$0804
LanguageCodePage=936

[CustomMessages]
AddToPath=将 zigzag-cli 添加到 PATH，以便在终端中使用
