@check_pr_5060
Feature: Check that PR 5060 does not regress

	Scenario: <Routes> lets only the newest navigation complete
		Given I load the path /5060/nested
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I click the button to-other
		And I click the button release-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see is_routing has the text false

	Scenario: <FlatRoutes> lets only the newest navigation complete
		Given I load the path /5060/flat
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I click the button to-other
		And I click the button release-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see is_routing has the text false

	Scenario: <Routes> clears is_routing when it shows the fallback
		Given I load the path /5060/nested
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		And I click the button to-nowhere
		And I wait 200ms
		Then I see result has the text not found
		And I see is_routing has the text false
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text not found
		And I see is_routing has the text false

	Scenario: <FlatRoutes> clears is_routing when it shows the fallback
		Given I load the path /5060/flat
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		And I click the button to-nowhere
		And I wait 200ms
		Then I see result has the text not found
		And I see is_routing has the text false
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text not found
		And I see is_routing has the text false

	Scenario: <FlatRoutes> does not show the load of a route it has left
		Given I load the path /5060/flat
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		And I click the button to-home
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		And I click the button release-page-first
		And I wait 200ms
		Then I see result has the text home
		And I see is_routing has the text true
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see is_routing has the text false

	Scenario: <FlatRoutes> shows a route whose params change while it loads
		Given I load the path /5060/flat
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-item-1
		And I wait 200ms
		And I click the button to-item-2
		And I wait 200ms
		And I click the button release-item
		And I wait 200ms
		Then I see result has the text 2
		And I see is_routing has the text false

	Scenario: <Routes> does not wait for a child route that nothing renders
		Given I load the path /5060/nested
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-hidden-x
		And I wait 200ms
		And I click the button to-hidden-y
		And I wait 200ms
		Then I see is_routing has the text false
		When I click the button to-hidden-mid-a
		And I wait 200ms
		And I click the button to-hidden-mid-b
		And I wait 200ms
		Then I see is_routing has the text false
		And I see result has the text hidden

	Scenario: <Routes> does not wait for a child route whose <Outlet/> goes away
		Given I load the path /5060/nested
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-toggle-x
		And I wait 200ms
		And I click the button to-toggle-y
		And I wait 200ms
		Then I see is_routing has the text true
		When I click the button hide-outlet
		And I wait 200ms
		Then I see is_routing has the text false

	Scenario: <Routes> waits for a layout that is still loading when its child changes
		Given I load the path /5060/nested
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-layout-x
		And I wait 200ms
		And I click the button to-layout-y
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		When I click the button release-layout
		And I wait 200ms
		Then I see is_routing has the text true
		When I click the button release-y
		And I wait 200ms
		Then I see result has the text y
		And I see is_routing has the text false

	Scenario: A link changes the URL only once the page of the newest one is shown
		Given I load the path /5060/links
		When I wait 500ms
		And I select the link page
		And I select the link other
		And I click the button release-page
		And I wait 200ms
		Then I see result has the text home
		And I see the path is /5060/links
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see the path is /5060/links/other

	Scenario: <Routes> waits for a child whose <Outlet/> is not created again
		Given I load the path /5060/recreated/1/posts
		When I wait 500ms
		And I select the link photos-1
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text posts
		And I see the path is /5060/recreated/1/posts
		When I click the button release-photos
		And I wait 200ms
		Then I see result has the text photos
		And I see is_routing has the text false
		And I see the path is /5060/recreated/1/photos

	Scenario: <Routes> waits for a child whose <Outlet/> is created again
		Given I load the path /5060/recreated/1/posts
		When I wait 500ms
		And I select the link photos-2
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text posts
		And I see the path is /5060/recreated/1/posts
		When I click the button release-photos
		And I wait 200ms
		Then I see result has the text photos
		And I see is_routing has the text false
		And I see the path is /5060/recreated/2/photos
