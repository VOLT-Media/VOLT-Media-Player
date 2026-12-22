' Shows a picture from the server. Only people who are signed in may fetch those, so the request
' carries both tokens, and pictures from anywhere else never get to see them.
sub ShowPicture(poster as object, path as string)
    if path = ""
        poster.uri = ""
        return
    end if
    server = m.global.server
    address = FullAddress(path, server.origin)
    own = IsOnServer(address, server.origin)
    agent = CreateObject("roHttpAgent")
    if Left(address, 8) = "https://" then agent.SetCertificatesFile("common:/certs/ca-bundle.crt")
    if own
        agent.AddHeader("X-Volt-Client", server.clientToken)
        agent.AddHeader("Authorization", "Bearer " + server.accessToken)
    end if
    poster.setHttpAgent(agent)
    if not own and Left(address, 8) <> "https://" then address = ""
    poster.uri = address
end sub
