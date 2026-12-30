@check_pr_5072
Feature: Check that PR 5072 does not regress

	Scenario: <Routes> waits for a child whose <Outlet/> is created again while the child loads
		Given I load the path /5072/1/posts
		When I wait 500ms
		And I select the link photos-2
		And I wait 200ms
		Then I see is_routing has the text true
		When I click the button release-user
		And I wait 200ms
		Then I see is_routing has the text true
		And I see the path is /5072/1/posts
		When I click the button release-photos
		And I wait 200ms
		Then I see result has the text photos
		And I see user has the text 2
		And I see is_routing has the text false
		And I see the path is /5072/2/photos
