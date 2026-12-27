@check_pr_5075
Feature: Check that PR 5075 does not regress

	Scenario: A `Suspend` that is cleaned up as soon as it has loaded is not rendered
		Given I load the path /5075/suspend
		When I wait 500ms
		And I click the button load
		And I wait 200ms
		Then I see shown has the text false
		And I see late has the text false

	Scenario: <Routes> holds the fallback until the new page has loaded
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		Then I see result has the text not found
		When I click the button to-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see is_routing has the text false

	Scenario: <Routes> stops holding the fallback when the router is unmounted
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		Then I see is_routing has the text true
		When I click the button unmount
		And I wait 200ms
		Then I see is_routing has the text false

	Scenario: A nested <Routes> does not hide what the route around it provides
		Given I load the path /5075/team/7
		When I wait 500ms
		Then I see result has the text team 7
		And I see member has the text member
		When I load the path /5075/team/7/list
		And I wait 500ms
		Then I see result has the text list
		And I see after has the text team 7

	Scenario: <Routes> holds the previous page until the child of a new layout has loaded
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link layout/page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see layout has the text layout 1
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/page

	Scenario: <Routes> waits for the data of a lazy page in a new layout, and releases it with the page
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link layout/data
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		When I click the button release-data
		And I wait 200ms
		Then I see result has the text data
		And I see live-data has the text 1
		And I see is_routing has the text false
		When I select the link layout/page
		And I wait 200ms
		And I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see live-data has the text 0

	Scenario: <Routes> shows the newest child of a new layout that is still loading
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link layout/page
		And I wait 200ms
		And I select the link layout/other
		And I wait 200ms
		And I click the button release-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see layout has the text layout 1
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/other

	Scenario: <Routes> shows the newest params of a page in a new layout
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link layout/item/1
		And I wait 200ms
		And I select the link layout/item/2
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-item
		And I wait 200ms
		Then I see result has the text item2
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/item/2

	Scenario: <Routes> shows a page that reads a signal with the newest value of the signal
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link layout/version
		And I wait 200ms
		And I click the button next-version
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		When I click the button release-version
		And I wait 200ms
		Then I see result has the text version2

	Scenario: <Routes> does not wait for a page that its layout does not render
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link hidden/data
		And I wait 200ms
		Then I see hidden has the text hidden
		And I see is_routing has the text false

	Scenario: A layout that shows its <Outlet/> late does not show a page that has been replaced
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link hidden/redirect
		And I wait 200ms
		And I select the link hidden/slow
		And I wait 200ms
		And I click the button show
		And I wait 200ms
		Then I see the path is /5075/links/hidden/slow
		When I click the button release-slow
		And I wait 200ms
		Then I see result has the text slow

	Scenario: <Routes> keeps the page in a layout that creates its <Outlet/> again while it is being replaced
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link data
		And I wait 200ms
		And I click the button release-data
		And I wait 200ms
		And I select the link layout/page
		And I wait 200ms
		And I select the link data
		And I wait 200ms
		And I click the button again
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text data
		When I select the link away
		And I wait 200ms
		And I click the button again
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text data
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page

	Scenario: A page stays alive while a `Suspend` in the page that replaces it still shows it
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link first
		And I wait 200ms
		And I select the link second
		And I wait 200ms
		And I click the button next-version
		And I wait 200ms
		Then I see result has the text version 2
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text second

	Scenario: An <ErrorBoundary> around the <Outlet/> catches what a page throws while it is created
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link layout/error
		And I wait 200ms
		Then I see result has the text caught

	Scenario: <Routes> holds a page whose params change, and shows it with the newest ones
		Given I load the path /5075/router/item/1
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button release-item
		And I wait 200ms
		Then I see result has the text item1
		When I click the button to-item-2
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text item1
		When I click the button to-item-1
		And I wait 200ms
		And I click the button release-item
		And I wait 200ms
		Then I see result has the text item1
		And I see is_routing has the text false

	Scenario: <Routes> shows the newest of two navigations away from the fallback
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-page
		And I wait 200ms
		And I click the button to-layout-other
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see layout has the text layout 1
		And I see is_routing has the text false

	Scenario: <Routes> holds the fallback when a second navigation replaces the child of a lazy layout that is still loading
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-lazy-page
		And I wait 200ms
		And I click the button to-lazy-other
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-chunk
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see layout has the text layout 1
		And I see is_routing has the text false

	Scenario: <Routes> holds the fallback when a second navigation changes the params below a lazy layout that is still loading
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-lazy-item-1
		And I wait 200ms
		And I click the button to-lazy-item-2
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-chunk
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-item
		And I wait 200ms
		Then I see result has the text item2
		And I see layout has the text layout 1
		And I see is_routing has the text false

	Scenario: <Routes> creates a layout below a lazy one once, although its page loads later
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-lazy-page
		And I wait 200ms
		And I click the button to-lazy-nested-data
		And I wait 200ms
		And I click the button release-chunk
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-data
		And I wait 200ms
		Then I see result has the text data
		And I see nested has the text nested 1
		And I see is_routing has the text false

	Scenario: A redirect does not happen once another navigation has replaced it
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-lazy-redirect
		And I wait 200ms
		And I click the button to-lazy-slow
		And I wait 200ms
		And I click the button release-chunk
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-slow
		And I wait 200ms
		Then I see result has the text slow
		And I see is_routing has the text false

	Scenario: A router that is unmounted stops loading the page
		Given I load the path /5075/router/nowhere
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-lazy-slow
		And I wait 200ms
		And I click the button unmount
		And I wait 200ms
		And I click the button release-slow
		And I wait 200ms
		Then I see slow-loads has the text 0
