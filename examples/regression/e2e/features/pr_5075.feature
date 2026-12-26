@check_pr_5075
Feature: Check that PR 5075 does not regress

	Scenario: <Routes> holds the previous page until the child of a new layout has loaded
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see layout has the text layout
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/page

	Scenario: <Routes> shows the newest child of a new layout that is still loading
		Given I load the path /5075/links
		When I wait 500ms
		And I select the link page
		And I wait 200ms
		And I select the link other
		And I wait 200ms
		And I click the button release-page
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text home
		And I see the path is /5075/links
		When I click the button release-other
		And I wait 200ms
		Then I see result has the text other
		And I see is_routing has the text false
		And I see the path is /5075/links/layout/other

	Scenario: <Routes> holds the fallback until the new page has loaded
		Given I load the path /5075/fallback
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

	Scenario: <Routes> shows the newest of two navigations away from the fallback
		Given I load the path /5075/fallback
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
		And I see layout has the text layout
		And I see is_routing has the text false

	Scenario: <Routes> holds the fallback when a second navigation replaces the child of a lazy layout that is still loading
		Given I load the path /5075/fallback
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
		And I see layout has the text layout
		And I see is_routing has the text false

	Scenario: <Routes> holds the fallback when a second navigation changes the params below a lazy layout that is still loading
		Given I load the path /5075/fallback
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button to-lazy-id-1
		And I wait 200ms
		And I click the button to-lazy-id-2
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-chunk
		And I wait 200ms
		Then I see is_routing has the text true
		And I see result has the text not found
		When I click the button release-page
		And I wait 200ms
		Then I see result has the text page
		And I see layout has the text layout
		And I see is_routing has the text false
