sub init()
    look = Theme()
    m.keyboard = Add(m.top, "DynamicMiniKeyboard", { translation: [look.left, 170] })
    m.keyboard.textEditBox.hintText = "Movies and shows"
    m.keyboard.observeField("text", "OnTyping")
    m.grid = Add(m.top, "MarkupGrid", {
        itemComponentName: "Card", translation: [790, 160], itemSize: [240, 430], itemSpacing: [20, 12],
        numColumns: 4, numRows: 3, drawFocusFeedback: false, vertFocusAnimationStyle: "fixedFocus", visible: false
    })
    m.grid.observeField("itemSelected", "OnSelected")
    m.heading = AddText(m.top, "heading", "", 800, 400, 1000)
    m.words = AddText(m.top, "body", "Type part of a name, or hold the microphone button on your remote and say it.", 800, 450, 900, 3)
    m.words.color = look.quiet
    m.delay = AddTimer(0.4, "Search")
    m.global.server.observeField("changes", "Search")
    Focus(m.keyboard)
end sub

' Waits for a pause in the typing.
sub OnTyping()
    m.delay.control = "stop"
    m.delay.control = "start"
end sub

sub Search()
    m.query = m.keyboard.text.trim()
    if m.query = ""
        m.asked = invalid
        ShowWords("", "Type part of a name, or hold the microphone button on your remote and say it.")
        return
    end if
    m.asked = AskGraph("Search", { "query": m.query, "page": PageOf(0) }, "OnFound")
end sub

sub ShowWords(heading as string, words as string)
    if Has(m.grid) then Focus(m.keyboard)
    m.grid.visible = false
    m.heading.text = heading
    m.words.text = words
end sub

sub OnFound(event as object)
    if not IsAnswerTo(event, m.asked) then return
    answer = event.getData()
    if not answer.ok
        ShowWords("Search didn’t work", answer.message)
        return
    end if
    content = CreateObject("roSGNode", "ContentNode")
    for each group in answer.data.playerSearch.libraries
        if group.library.kind <> "MUSIC"
            for each item in group.items
                content.appendChild(TitleCard(item, group.library.slug))
            end for
        end if
    end for
    if content.getChildCount() = 0
        ShowWords("No matches", "Nothing on your server matches “" + m.query + "”. Check the spelling, or try fewer letters.")
        return
    end if
    index = 0
    if Has(m.grid) and m.grid.itemFocused < content.getChildCount() then index = m.grid.itemFocused
    m.heading.text = ""
    m.words.text = ""
    m.grid.content = content
    m.grid.jumpToItem = index
    m.grid.visible = true
end sub

function FocusedCard() as object
    if m.grid.content = invalid then return invalid
    return m.grid.content.getChild(m.grid.itemFocused)
end function

sub OnSelected()
    card = FocusedCard()
    if card <> invalid then OpenScreen("TitleScreen", { librarySlug: card.item.librarySlug, titleSlug: card.item.titleSlug })
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press then return false
    if Has(m.keyboard)
        if key = "right" and m.grid.visible
            Focus(m.grid)
            return true
        end if
    else if Has(m.grid)
        card = FocusedCard()
        if key = "left" or key = "back"
            Focus(m.keyboard)
            return true
        else if key = "play" and card <> invalid
            OpenScreen("PlayerScreen", CardPlayback(card))
            return true
        else if key = "options"
            OnSelected()
            return true
        end if
    end if
    return false
end function
