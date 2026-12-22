' Asks for a line of text with Roku's own keyboard, which also takes the voice remote and the
' phone app. `finished` gets the text, and is not called when the person goes back.
sub AskForText(options as object, finished as function)
    dialog = CreateObject("roSGNode", "StandardKeyboardDialog")
    dialog.title = options.title
    dialog.message = [options.message]
    button = "Continue"
    if options.button <> invalid then button = options.button
    dialog.buttons = [button, "Cancel"]
    if options.text <> invalid
        dialog.text = options.text
        ' So that erasing and typing start at the end.
        dialog.textEditBox.cursorPosition = Len(options.text)
    end if
    if options.secret = true
        dialog.keyboardDomain = "password"
        dialog.textEditBox.secureMode = true
    else if options.numbers = true
        dialog.keyboardDomain = "numeric"
    end if
    dialog.observeField("buttonSelected", "OnTyped")
    dialog.observeField("wasClosed", "OnTypingOver")
    m.typing = { dialog: dialog, finished: finished }
    m.top.getScene().dialog = dialog
end sub

sub OnTyped(event as object)
    typing = m.typing
    if typing = invalid then return
    text = typing.dialog.text
    m.typing = invalid
    typing.dialog.close = true
    TakeFocusBack()
    finished = typing.finished
    if event.getData() = 0 then finished(text)
end sub

sub OnTypingOver()
    if m.typing = invalid then return
    m.typing = invalid
    TakeFocusBack()
end sub
